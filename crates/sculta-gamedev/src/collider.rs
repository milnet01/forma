//! Physics collision proxy generators: Box, Sphere, Capsule, Exact 3D Convex Hull (with PhysX/Jolt
//! `max_verts <= 32` fast-path cap), and CoACD-inspired Recursive Cutting-Plane Convex Decomposition
//! accelerated by Hullyeah's compiled-in `int8` Hull Split-Plane Scorer (`hull_policy.rs`) + PCA &
//! diagonal axes.

use crate::engine::{ColliderNamingKind, GameEngine};
use crate::hull_policy::{extract_plane_features, score_plane, PlaneQuery, SPLIT_FRACS};
use crate::{GameError, Result};
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::primitives::{make_box, make_cylinder, make_sphere};
use sculta_core::remesh::bisect_mesh;
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};
use smallvec::smallvec;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// Default PhysX / Jolt / UE5 `UCX_` fast-path vertex cap per convex hull.
pub const DEFAULT_MAX_HULL_VERTS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColliderKind {
    Box,
    Sphere,
    Capsule,
    ConvexHull,
    #[default]
    ConvexDecomp,
}

impl ColliderKind {
    #[must_use]
    pub fn naming_kind(self) -> ColliderNamingKind {
        match self {
            Self::Box => ColliderNamingKind::Box,
            Self::Sphere => ColliderNamingKind::Sphere,
            Self::Capsule => ColliderNamingKind::Capsule,
            Self::ConvexHull | Self::ConvexDecomp => ColliderNamingKind::Convex,
        }
    }
}

impl FromStr for ColliderKind {
    type Err = GameError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "box" | "aabb" | "ubx" => Ok(Self::Box),
            "sphere" | "usp" => Ok(Self::Sphere),
            "capsule" | "ucp" => Ok(Self::Capsule),
            "hull" | "convex" | "convex_hull" | "convex-hull" => Ok(Self::ConvexHull),
            "decomp" | "convex_decomp" | "convex-decomp" | "coacd" | "ucx" => {
                Ok(Self::ConvexDecomp)
            }
            other => Err(GameError::InvalidOption(format!(
                "unknown collider kind '{other}' (expected: box, sphere, capsule, convex_hull, convex_decomp)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColliderSummary {
    pub name: String,
    pub kind: ColliderKind,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub volume: f64,
    pub watertight: bool,
    pub bbox_min: [f64; 3],
    pub bbox_max: [f64; 3],
}

#[derive(Debug, Clone)]
pub struct GeneratedCollider {
    pub name: String,
    pub kind: ColliderKind,
    pub mesh: PolyMesh,
    pub volume: f64,
    pub watertight: bool,
    pub bbox_min: [f64; 3],
    pub bbox_max: [f64; 3],
}

impl GeneratedCollider {
    #[must_use]
    pub fn summary(&self) -> ColliderSummary {
        let tri_count: usize = self
            .mesh
            .faces
            .iter()
            .map(|f| f.verts.len().saturating_sub(2))
            .sum();
        ColliderSummary {
            name: self.name.clone(),
            kind: self.kind,
            vertex_count: self.mesh.verts.len(),
            triangle_count: tri_count,
            volume: self.volume,
            watertight: self.watertight,
            bbox_min: self.bbox_min,
            bbox_max: self.bbox_max,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColliderReport {
    pub kind: ColliderKind,
    pub engine: GameEngine,
    pub hull_count: usize,
    pub max_hull_verts: usize,
    pub visual_volume: f64,
    pub collider_volume: f64,
    /// `collider_volume / visual_volume` (`1.0` = exact fit; lower is tighter).
    pub tightness_ratio: f64,
    /// `1.0 - (visual_volume / single_hull_volume)` in `[0.0, 1.0]`.
    pub concavity: f64,
    pub colliders: Vec<ColliderSummary>,
}

fn translate_mesh(mut mesh: PolyMesh, delta: Vec3) -> PolyMesh {
    for v in &mut mesh.verts {
        *v += delta;
    }
    mesh
}

fn make_box_collider(mesh: &PolyMesh) -> PolyMesh {
    let bb = mesh.aabb();
    let sz = bb.size();
    translate_mesh(
        make_box(sz.x.max(1e-4), sz.y.max(1e-4), sz.z.max(1e-4), 1),
        bb.center(),
    )
}

fn make_sphere_collider(mesh: &PolyMesh) -> PolyMesh {
    let bb = mesh.aabb();
    let center = bb.center();
    let radius = mesh
        .verts
        .iter()
        .map(|&v| (v - center).len())
        .fold(1e-4_f64, f64::max);
    translate_mesh(make_sphere(radius, 16, 10, 1), center)
}

fn make_capsule_collider(mesh: &PolyMesh) -> PolyMesh {
    let bb = mesh.aabb();
    let sz = bb.size();
    let center = bb.center();

    let (axis, half_len, radius) = if sz.z >= sz.x && sz.z >= sz.y {
        let r = 0.5 * sz.x.max(sz.y).max(1e-4);
        let hl = (0.5 * sz.z - r).max(0.0);
        (Vec3::Z, hl, r)
    } else if sz.x >= sz.y {
        let r = 0.5 * sz.y.max(sz.z).max(1e-4);
        let hl = (0.5 * sz.x - r).max(0.0);
        (Vec3::X, hl, r)
    } else {
        let r = 0.5 * sz.x.max(sz.z).max(1e-4);
        let hl = (0.5 * sz.y - r).max(0.0);
        (Vec3::Y, hl, r)
    };

    if half_len <= 1e-4 {
        return make_sphere_collider(mesh);
    }

    let cap_a = make_sphere(radius, 14, 8, 1);
    let mut pts: Vec<Vec3> = Vec::with_capacity(cap_a.verts.len() * 2);
    for &v in &cap_a.verts {
        pts.push(center + axis * half_len + v);
        pts.push(center - axis * half_len + v);
    }
    convex_hull_3d_capped(&pts, DEFAULT_MAX_HULL_VERTS)
        .unwrap_or_else(|| translate_mesh(make_cylinder(radius, half_len * 2.0, 14, 1), center))
}

fn extract_horizon(faces: &[[usize; 3]], visible: &[bool]) -> Vec<(usize, usize)> {
    let mut vis_edges: HashSet<(usize, usize)> = HashSet::new();
    for (fi, &[a, b, c]) in faces.iter().enumerate() {
        if visible[fi] {
            vis_edges.insert((a, b));
            vis_edges.insert((b, c));
            vis_edges.insert((c, a));
        }
    }
    vis_edges
        .iter()
        .copied()
        .filter(|&(u, v)| !vis_edges.contains(&(v, u)))
        .collect()
}

fn is_simple_cycle(horizon: &[(usize, usize)]) -> bool {
    if horizon.len() < 3 {
        return false;
    }
    let mut next_map: HashMap<usize, usize> = HashMap::with_capacity(horizon.len());
    for &(u, v) in horizon {
        if next_map.insert(u, v).is_some() {
            return false;
        }
    }
    let start = horizon[0].0;
    let mut cur = start;
    for _ in 0..horizon.len() {
        let Some(&nxt) = next_map.get(&cur) else {
            return false;
        };
        cur = nxt;
    }
    cur == start
}

/// Pure-Rust exact 3D incremental Quickhull (uncapped up to 256 vertices).
#[must_use]
pub fn convex_hull_3d(raw_points: &[Vec3]) -> Option<PolyMesh> {
    convex_hull_3d_capped(raw_points, 256)
}

/// Pure-Rust exact 3D incremental Quickhull capped at `max_verts` (`4..=256`, default `32` for
/// PhysX / Jolt / UE5 `UCX_` convex collision fast-paths).
///
/// Inserts the globally farthest exterior point at each step until either all points are enclosed
/// or `max_verts` hull vertices are reached, ensuring watertightness and strict outward winding.
#[must_use]
pub fn convex_hull_3d_capped(raw_points: &[Vec3], max_verts: usize) -> Option<PolyMesh> {
    let max_verts = max_verts.clamp(4, 256);
    if raw_points.len() < 4 {
        return None;
    }

    let mut bmin = raw_points[0];
    let mut bmax = raw_points[0];
    for &p in raw_points {
        bmin = bmin.min(p);
        bmax = bmax.max(p);
    }
    let diag = (bmax - bmin).len();
    if diag <= 1e-9 {
        return None;
    }
    let merge_eps = (diag * 1e-6).max(1e-8);
    let merge_sq = merge_eps * merge_eps;

    // Kept points by grid cell, so a large mesh does not compare every pair.
    let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut pts: Vec<Vec3> = Vec::with_capacity(raw_points.len());
    for &p in raw_points {
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            continue;
        }
        let cell = [p.x, p.y, p.z].map(|c| (c / merge_eps).floor() as i64);
        let near = (-1..=1).flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| [x, y, z])));
        let taken = near.into_iter().any(|d| {
            let key = [0, 1, 2].map(|k| cell[k].saturating_add(d[k]));
            cells.get(&key).is_some_and(|ids| ids.iter().any(|&i| (p - pts[i]).len_sq() <= merge_sq))
        });
        if !taken {
            cells.entry(cell).or_default().push(pts.len());
            pts.push(p);
        }
    }
    if pts.len() < 4 {
        return None;
    }

    // 1. Maximal-volume initial tetrahedron (i0, i1, i2, i3)
    let mut i0 = 0usize;
    for (i, p) in pts.iter().enumerate() {
        if p.x < pts[i0].x
            || ((p.x - pts[i0].x).abs() <= 1e-12 && p.y < pts[i0].y)
            || ((p.x - pts[i0].x).abs() <= 1e-12
                && (p.y - pts[i0].y).abs() <= 1e-12
                && p.z < pts[i0].z)
        {
            i0 = i;
        }
    }
    let mut i1 = i0;
    let mut best_d2 = -1.0_f64;
    for (i, &p) in pts.iter().enumerate() {
        let d2 = (p - pts[i0]).len_sq();
        if d2 > best_d2 {
            best_d2 = d2;
            i1 = i;
        }
    }
    if best_d2 <= merge_sq {
        return None;
    }

    let edge01 = (pts[i1] - pts[i0]).normalized();
    let mut i2 = i0;
    let mut best_line = -1.0_f64;
    for (i, &p) in pts.iter().enumerate() {
        if i == i0 || i == i1 {
            continue;
        }
        let d2 = (p - pts[i0]).cross(edge01).len_sq();
        if d2 > best_line {
            best_line = d2;
            i2 = i;
        }
    }
    if best_line <= merge_sq {
        return None;
    }

    let plane_n = (pts[i1] - pts[i0]).cross(pts[i2] - pts[i0]).normalized();
    let mut i3 = i0;
    let mut best_plane = -1.0_f64;
    for (i, &p) in pts.iter().enumerate() {
        if i == i0 || i == i1 || i == i2 {
            continue;
        }
        let dist = (p - pts[i0]).dot(plane_n).abs();
        if dist > best_plane {
            best_plane = dist;
            i3 = i;
        }
    }
    if best_plane <= merge_eps {
        let sz = bmax - bmin;
        let center = (bmin + bmax) * 0.5;
        return Some(translate_mesh(
            make_box(sz.x.max(1e-4), sz.y.max(1e-4), sz.z.max(1e-4), 1),
            center,
        ));
    }

    let center = (pts[i0] + pts[i1] + pts[i2] + pts[i3]) * 0.25;
    let orient_tri = |a: usize, b: usize, c: usize| -> [usize; 3] {
        let n = (pts[b] - pts[a]).cross(pts[c] - pts[a]);
        if n.dot(pts[a] - center) < 0.0 {
            [a, c, b]
        } else {
            [a, b, c]
        }
    };

    let mut faces: Vec<[usize; 3]> = vec![
        orient_tri(i0, i1, i2),
        orient_tri(i0, i1, i3),
        orient_tri(i1, i2, i3),
        orient_tri(i2, i0, i3),
    ];

    let plane_tol = (diag * 1e-7).max(1e-9);
    let insert_eps = if max_verts < 256 {
        (diag * 3e-4).max(1e-5)
    } else {
        plane_tol
    };
    let mut active: Vec<usize> = (0..pts.len())
        .filter(|&i| i != i0 && i != i1 && i != i2 && i != i3)
        .collect();

    // Incrementally insert the globally farthest exterior point until `max_verts` hull vertices
    let mut used_verts = 4usize;
    let mut rejects = 0usize;

    while used_verts < max_verts && !active.is_empty() && rejects < 16 {
        let planes: Vec<(Vec3, f64)> = faces
            .iter()
            .map(|&[a, b, c]| {
                let n = (pts[b] - pts[a]).cross(pts[c] - pts[a]).normalized();
                (n, n.dot(pts[a]))
            })
            .collect();

        let mut best_pt: Option<usize> = None;
        let mut best_dist = insert_eps;
        let mut next_active = Vec::with_capacity(active.len());
        for &pi in &active {
            let p = pts[pi];
            let mut max_out = 0.0_f64;
            for &(n, d) in &planes {
                let dist = n.dot(p) - d;
                if dist > max_out {
                    max_out = dist;
                }
            }
            if max_out > insert_eps {
                next_active.push(pi);
                if max_out > best_dist {
                    best_dist = max_out;
                    best_pt = Some(pi);
                }
            }
        }
        active = next_active;

        let Some(pi) = best_pt else {
            break;
        };
        active.retain(|&i| i != pi);
        let p = pts[pi];

        let mut visible = vec![false; faces.len()];
        let mut vis_cnt = 0usize;
        for (fi, &(n, d)) in planes.iter().enumerate() {
            if n.dot(p) - d > plane_tol {
                visible[fi] = true;
                vis_cnt += 1;
            }
        }
        if vis_cnt == 0 || vis_cnt >= faces.len() {
            rejects += 1;
            continue;
        }

        let mut horizon = extract_horizon(&faces, &visible);
        // Expand visible set across nearly-coplanar faces if horizon isn't a single simple cycle
        for _ in 0..6 {
            if is_simple_cycle(&horizon) {
                break;
            }
            let mut expanded = false;
            for (fi, &f) in faces.iter().enumerate() {
                if visible[fi] {
                    continue;
                }
                let touches = horizon.iter().any(|&(u, v)| {
                    (f[0] == v && f[1] == u) || (f[1] == v && f[2] == u) || (f[2] == v && f[0] == u)
                });
                if touches && planes[fi].0.dot(p) - planes[fi].1 > -plane_tol * 50.0 {
                    visible[fi] = true;
                    vis_cnt += 1;
                    expanded = true;
                }
            }
            if !expanded {
                break;
            }
            horizon = extract_horizon(&faces, &visible);
        }

        if vis_cnt >= faces.len() || !is_simple_cycle(&horizon) {
            rejects += 1;
            continue;
        }

        let mut next_faces = Vec::with_capacity(faces.len() - vis_cnt + horizon.len());
        for (fi, f) in faces.into_iter().enumerate() {
            if !visible[fi] {
                next_faces.push(f);
            }
        }
        for (u, v) in horizon {
            next_faces.push(orient_tri(u, v, pi));
        }
        faces = next_faces;
        used_verts += 1;
    }

    let mut vert_map: HashMap<usize, usize> = HashMap::new();
    let mut mesh = PolyMesh::new();
    for [a, b, c] in faces {
        let mut map_v = |old: usize| -> usize {
            if let Some(&nv) = vert_map.get(&old) {
                nv
            } else {
                let nv = mesh.add_vert(pts[old]);
                vert_map.insert(old, nv);
                nv
            }
        };
        let na = map_v(a);
        let nb = map_v(b);
        let nc = map_v(c);
        if na != nb && nb != nc && nc != na {
            mesh.add_face(smallvec![na, nb, nc], 1, Some("collider"));
        }
    }
    mesh.ensure_outward_winding();
    if mesh.faces.len() >= 4 {
        Some(mesh)
    } else {
        None
    }
}

/// 3×3 symmetric Jacobi eigensolver returning the 3 orthonormal PCA axes of `verts`.
fn pca_axes(verts: &[Vec3]) -> [Vec3; 3] {
    if verts.len() < 3 {
        return [Vec3::X, Vec3::Y, Vec3::Z];
    }
    let mut mean = Vec3::ZERO;
    for &v in verts {
        mean += v;
    }
    mean = mean / verts.len() as f64;

    let mut a = [[0.0_f64; 3]; 3];
    for &v in verts {
        let d = v - mean;
        a[0][0] += d.x * d.x;
        a[0][1] += d.x * d.y;
        a[0][2] += d.x * d.z;
        a[1][1] += d.y * d.y;
        a[1][2] += d.y * d.z;
        a[2][2] += d.z * d.z;
    }
    a[1][0] = a[0][1];
    a[2][0] = a[0][2];
    a[2][1] = a[1][2];

    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..16 {
        let mut p = 0usize;
        let mut q = 1usize;
        let mut max_off = a[0][1].abs();
        if a[0][2].abs() > max_off {
            max_off = a[0][2].abs();
            p = 0;
            q = 2;
        }
        if a[1][2].abs() > max_off {
            max_off = a[1][2].abs();
            p = 1;
            q = 2;
        }
        if max_off < 1e-12 {
            break;
        }
        let tau = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;

        for r in 0..3 {
            if r != p && r != q {
                let arp = a[r][p];
                let arq = a[r][q];
                a[r][p] = c * arp - s * arq;
                a[p][r] = a[r][p];
                a[r][q] = s * arp + c * arq;
                a[q][r] = a[r][q];
            }
            let vrp = v[r][p];
            let vrq = v[r][q];
            v[r][p] = c * vrp - s * vrq;
            v[r][q] = s * vrp + c * vrq;
        }
    }

    [
        Vec3::new(v[0][0], v[1][0], v[2][0]).normalized(),
        Vec3::new(v[0][1], v[1][1], v[2][1]).normalized(),
        Vec3::new(v[0][2], v[1][2], v[2][2]).normalized(),
    ]
}

fn mesh_tris_xyz(mesh: &PolyMesh) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
            out.push([
                mesh.verts[f.verts[c0]],
                mesh.verts[f.verts[c1]],
                mesh.verts[f.verts[c2]],
            ]);
        }
    }
    out
}

fn measure_hull_concavity(part: &PolyMesh, max_hull_verts: usize) -> (PolyMesh, f64, f64, f64) {
    let inv = MeshInvariants::compute(part);
    let vol = inv.volume.abs();
    let hull = convex_hull_3d_capped(&part.verts, max_hull_verts)
        .unwrap_or_else(|| make_box_collider(part));
    let hull_vol = MeshInvariants::compute(&hull).volume.abs().max(1e-12);
    let concavity = (1.0 - (vol / hull_vol)).clamp(0.0, 1.0);
    (hull, vol, hull_vol, concavity)
}

/// CoACD-inspired recursive watertight plane-bisection convex decomposition accelerated by
/// Hullyeah's `int8` Hull Split-Plane Scorer (`hull_policy.rs`) + PCA & diagonal axes.
///
/// Pre-ranks all `(axis, frac)` candidate planes in microseconds via `score_plane` and only
/// runs exact watertight `bisect_mesh` on the Top-4 predicted winners!
fn decompose_convex_hulls(
    mesh: &PolyMesh,
    max_hulls: usize,
    concavity_threshold: f64,
    max_hull_verts: usize,
) -> Vec<PolyMesh> {
    let max_hulls = max_hulls.clamp(1, 32);
    let threshold = concavity_threshold.clamp(0.01, 0.95);

    struct Node {
        part: PolyMesh,
        hull: PolyMesh,
        vol: f64,
        hull_vol: f64,
        concavity: f64,
        splittable: bool,
    }

    let (root_hull, root_v, root_hv, root_conc) = measure_hull_concavity(mesh, max_hull_verts);
    if max_hulls == 1 || root_conc <= threshold {
        return vec![root_hull];
    }
    let total_vol = root_v.max(1e-12);

    let mut nodes = vec![Node {
        part: mesh.clone(),
        hull: root_hull,
        vol: root_v,
        hull_vol: root_hv,
        concavity: root_conc,
        splittable: true,
    }];

    let diag_xy_p = Vec3::new(1.0, 1.0, 0.0).normalized();
    let diag_xy_m = Vec3::new(1.0, -1.0, 0.0).normalized();

    while nodes.len() < max_hulls {
        let target_idx = nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.splittable && n.concavity > threshold)
            .max_by(|(_, a), (_, b)| {
                (a.hull_vol * a.concavity).total_cmp(&(b.hull_vol * b.concavity))
            })
            .map(|(i, _)| i);

        let Some(idx) = target_idx else {
            break;
        };

        let part = &nodes[idx].part;
        let tris = mesh_tris_xyz(part);
        if tris.is_empty() {
            nodes[idx].splittable = false;
            continue;
        }
        let parent_hv = nodes[idx].hull_vol;
        let part_vol_share = (nodes[idx].vol / total_vol).clamp(0.0, 1.0);
        let rem_budget = ((max_hulls - nodes.len()) as f64 / max_hulls as f64).clamp(0.0, 1.0);

        // Candidate axes: 3 world axes + distinct PCA axes + XY diagonals (great for rings/tori!)
        let mut axes: Vec<(Vec3, bool)> = vec![
            (Vec3::X, false),
            (Vec3::Y, false),
            (Vec3::Z, false),
            (diag_xy_p, true),
            (diag_xy_m, true),
        ];
        for pa in pca_axes(&part.verts) {
            if pa.len_sq() > 0.5 && !axes.iter().any(|(a, _)| a.dot(pa).abs() > 0.96) {
                axes.push((pa, true));
            }
        }

        // Compute projection span along each axis
        let mut axis_spans: Vec<(Vec3, bool, f64, f64)> = Vec::with_capacity(axes.len());
        let mut max_span = 1e-5_f64;
        for (ax, is_pca) in axes {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for &v in &part.verts {
                let d = v.dot(ax);
                lo = lo.min(d);
                hi = hi.max(d);
            }
            let span = hi - lo;
            if span > 1e-4 {
                max_span = max_span.max(span);
                axis_spans.push((ax, is_pca, lo, span));
            }
        }

        // Score all candidate planes in microseconds with Hullyeah's `int8` hull policy
        let mut ranked: Vec<(f64, Vec3, f64)> = Vec::with_capacity(axis_spans.len() * SPLIT_FRACS.len());
        for &(ax, is_pca, lo, span) in &axis_spans {
            for &frac in &SPLIT_FRACS {
                let feat = extract_plane_features(
                    &tris,
                    &PlaneQuery {
                        axis: ax,
                        is_pca,
                        frac,
                        lo,
                        span,
                        max_span,
                        part_hull_vol: parent_hv,
                        part_vol_share,
                        cur_concavity: nodes[idx].concavity,
                        remaining_budget_frac: rem_budget,
                    },
                );
                let sc = score_plane(&feat);
                ranked.push((sc, ax, lo + span * frac));
            }
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));

        // Run exact watertight `bisect_mesh` only on the Top-5 policy-ranked planes!
        let mut best_split: Option<(f64, Node, Node)> = None;
        for &(_, axis, offset) in ranked.iter().take(5) {
            let Ok(left) = bisect_mesh(part, axis, offset, false, 10) else {
                continue;
            };
            let Ok(right) = bisect_mesh(part, axis, offset, true, 11) else {
                continue;
            };
            if left.faces.len() < 4 || right.faces.len() < 4 {
                continue;
            }
            let (lh, lv, lhv, lc) = measure_hull_concavity(&left, max_hull_verts);
            let (rh, rv, rhv, rc) = measure_hull_concavity(&right, max_hull_verts);
            if lv <= 1e-9 || rv <= 1e-9 {
                continue;
            }
            let combined_hv = lhv + rhv;
            if combined_hv < parent_hv * 0.97 {
                let is_better = match &best_split {
                    None => true,
                    Some((best_hv, _, _)) => combined_hv < *best_hv,
                };
                if is_better {
                    best_split = Some((
                        combined_hv,
                        Node {
                            part: left,
                            hull: lh,
                            vol: lv,
                            hull_vol: lhv,
                            concavity: lc,
                            splittable: true,
                        },
                        Node {
                            part: right,
                            hull: rh,
                            vol: rv,
                            hull_vol: rhv,
                            concavity: rc,
                            splittable: true,
                        },
                    ));
                }
            }
        }

        if let Some((_, left_node, right_node)) = best_split {
            nodes.swap_remove(idx);
            nodes.push(left_node);
            nodes.push(right_node);
        } else {
            nodes[idx].splittable = false;
        }
    }

    nodes.into_iter().map(|n| n.hull).collect()
}

/// Generate one or more physics colliders for `mesh`, named for `engine`, using `DEFAULT_MAX_HULL_VERTS`.
pub fn generate_colliders(
    asset_name: &str,
    mesh: &PolyMesh,
    kind: ColliderKind,
    engine: GameEngine,
    max_hulls: usize,
    concavity_threshold: f64,
) -> Result<(Vec<GeneratedCollider>, ColliderReport)> {
    generate_colliders_capped(
        asset_name,
        mesh,
        kind,
        engine,
        max_hulls,
        concavity_threshold,
        DEFAULT_MAX_HULL_VERTS,
    )
}

/// Generate physics colliders with explicit per-hull vertex cap (`max_hull_verts`, e.g. `32`).
pub fn generate_colliders_capped(
    asset_name: &str,
    mesh: &PolyMesh,
    kind: ColliderKind,
    engine: GameEngine,
    max_hulls: usize,
    concavity_threshold: f64,
    max_hull_verts: usize,
) -> Result<(Vec<GeneratedCollider>, ColliderReport)> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err(GameError::InvalidGeometry(
            "cannot generate collider for empty mesh".into(),
        ));
    }

    let max_hull_verts = max_hull_verts.clamp(4, 256);
    let visual_inv = MeshInvariants::compute(mesh);
    let visual_volume = visual_inv.volume.abs();
    let single_hull =
        convex_hull_3d_capped(&mesh.verts, max_hull_verts).unwrap_or_else(|| make_box_collider(mesh));
    let single_hull_vol = MeshInvariants::compute(&single_hull).volume.abs().max(1e-12);
    let concavity = (1.0 - (visual_volume / single_hull_vol)).clamp(0.0, 1.0);

    let raw_meshes: Vec<PolyMesh> = match kind {
        ColliderKind::Box => vec![make_box_collider(mesh)],
        ColliderKind::Sphere => vec![make_sphere_collider(mesh)],
        ColliderKind::Capsule => vec![make_capsule_collider(mesh)],
        ColliderKind::ConvexHull => vec![single_hull],
        ColliderKind::ConvexDecomp => {
            decompose_convex_hulls(mesh, max_hulls, concavity_threshold, max_hull_verts)
        }
    };

    let naming_kind = kind.naming_kind();
    let mut colliders = Vec::with_capacity(raw_meshes.len());
    let mut total_col_vol = 0.0_f64;

    for (i, cm) in raw_meshes.into_iter().enumerate() {
        let inv = MeshInvariants::compute(&cm);
        let vol = inv.volume.abs();
        total_col_vol += vol;
        let name = engine.format_collider_name(asset_name, naming_kind, i + 1);
        colliders.push(GeneratedCollider {
            name,
            kind,
            mesh: cm,
            volume: vol,
            watertight: inv.is_valid_solid(),
            bbox_min: inv.bbox_min,
            bbox_max: inv.bbox_max,
        });
    }

    let tightness_ratio = if visual_volume > 1e-12 {
        total_col_vol / visual_volume
    } else {
        1.0
    };

    let summaries = colliders.iter().map(GeneratedCollider::summary).collect();
    let report = ColliderReport {
        kind,
        engine,
        hull_count: colliders.len(),
        max_hull_verts,
        visual_volume,
        collider_volume: total_col_vol,
        tightness_ratio,
        concavity,
        colliders: summaries,
    };

    Ok((colliders, report))
}
