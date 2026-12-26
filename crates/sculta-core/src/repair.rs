//! Pure-Rust Topology-Preserving Mesh Healing & Repair (`repair_mesh`).
//!
//! Unlike voxel `remesh()`, `repair_mesh()` preserves original sharp CAD edges and faces
//! through a deterministic 6-stage pipeline:
//! 1. Sanitize non-finite/degenerate faces & remove duplicate faces
//! 2. Adaptive spatial-hash vertex welding
//! 3. Open-boundary T-junction edge splitting
//! 4. Non-manifold edge excess-face pruning
//! 5. Connected-component BFS winding propagation & outward orientation
//! 6. Newell-plane ear-clipping boundary hole filling

use crate::bvh4::Bvh4;
use crate::curves::{
    cross2d, ear_clip_2d, poly_area_2d, pt_in_poly_2d, pt_in_tri_2d,
    triangulate_polygon_with_holes_2d, HoleLoop2d, BRIDGE_SEARCH_BUDGET,
};
use crate::sorting::SharedSort as _;
use crate::invariants::MeshInvariants;
use crate::math::{Aabb, Vec3};
use crate::mesh::{Face, PolyMesh};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::{HashMap, HashSet};

/// Configuration for [`repair_mesh`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RepairOptions {
    /// Vertex weld tolerance (`0.0` = automatic `1e-6 * bbox_diag`).
    pub weld_tol: f64,
    /// Cap open boundary loops with ear-clipped triangles.
    pub fill_holes: bool,
    /// Propagate consistent winding per connected component and orient closed shells outward.
    pub fix_winding: bool,
}

impl Default for RepairOptions {
    fn default() -> Self {
        Self {
            weld_tol: 0.0,
            fill_holes: true,
            fix_winding: true,
        }
    }
}

/// Structured summary of repairs performed by [`repair_mesh`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepairReport {
    pub welded_verts: usize,
    pub removed_degenerate_faces: usize,
    pub removed_duplicate_faces: usize,
    pub split_t_junctions: usize,
    pub pruned_non_manifold_faces: usize,
    pub flipped_faces: usize,
    pub holes_filled: usize,
    pub fill_triangles: usize,
    pub watertight_before: bool,
    pub watertight_after: bool,
    pub non_manifold_before: usize,
    pub non_manifold_after: usize,
    pub boundary_before: usize,
    pub boundary_after: usize,
}

impl RepairReport {
    /// Compact 1-line summary suitable for agent observation notes.
    #[must_use]
    pub fn summary(&self, name: &str) -> String {
        let wt_a = if self.watertight_after { "ok" } else { "OPEN" };
        format!(
            "repair({name}): WT={wt_a} NM={}->{} B={}->{} (welded={} degen={} dup={} tjunc={} flipped={} holes={} fill_tris={})",
            self.non_manifold_before,
            self.non_manifold_after,
            self.boundary_before,
            self.boundary_after,
            self.welded_verts,
            self.removed_degenerate_faces,
            self.removed_duplicate_faces,
            self.split_t_junctions,
            self.flipped_faces,
            self.holes_filled,
            self.fill_triangles,
        )
    }
}

fn undir_edge(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

fn face_area_vec(verts: &[Vec3], ring: &[usize]) -> Vec3 {
    if ring.len() < 3 {
        return Vec3::ZERO;
    }
    let p0 = verts[ring[0]];
    let mut sum = Vec3::ZERO;
    for i in 1..(ring.len() - 1) {
        let e1 = verts[ring[i]] - p0;
        let e2 = verts[ring[i + 1]] - p0;
        sum += e1.cross(e2);
    }
    sum * 0.5
}

fn canonical_face_key(ring: &[usize]) -> SmallVec<[usize; 4]> {
    let mut k: SmallVec<[usize; 4]> = SmallVec::from_slice(ring);
    k.sort_unstable();
    k
}

/// A corner of a repaired face: its vertex, and where its UV, colour and normal come from, `t` of
/// the way from corner `from` of the old face to the next one.
#[derive(Clone, Copy)]
struct FaceCorner {
    vert: usize,
    from: usize,
    t: f64,
}

type Corners = SmallVec<[FaceCorner; 4]>;

/// Drops corners that repeat the vertex before them.
fn clean_corners(corners: &mut Corners) {
    corners.dedup_by_key(|c| c.vert);
    while corners.len() >= 2 && corners[0].vert == corners[corners.len() - 1].vert {
        corners.pop();
    }
}

fn set_corners(f: &mut Face, corners: &[FaceCorner]) {
    fn mix<const N: usize>(vals: &[[f32; N]], n: usize, corners: &[FaceCorner]) -> Vec<[f32; N]> {
        if vals.len() != n {
            return Vec::new();
        }
        let at = |c: &FaceCorner| {
            let (a, b) = (vals[c.from], vals[(c.from + 1) % n]);
            std::array::from_fn(|k| a[k] + (b[k] - a[k]) * c.t as f32)
        };
        corners.iter().map(at).collect()
    }
    let n = f.verts.len();
    f.uvs = mix(&f.uvs, n, corners);
    f.colors = mix(&f.colors, n, corners);
    f.normals = if f.normals.len() == n {
        let at = |c: &FaceCorner| {
            let (a, b) = (f.normals[c.from], f.normals[(c.from + 1) % n]);
            if c.t == 0.0 { a } else { (a + (b - a) * c.t).normalized() }
        };
        corners.iter().map(at).collect()
    } else {
        Vec::new()
    };
    f.verts = corners.iter().map(|c| c.vert).collect();
}

/// Heal a dirty, open, inconsistently wound, or cracked `PolyMesh` while preserving sharp edges.
#[must_use]
pub fn repair_mesh(mesh: &PolyMesh, opts: &RepairOptions) -> (PolyMesh, RepairReport) {
    let before = MeshInvariants::compute(mesh);
    let mut rep = RepairReport {
        watertight_before: before.watertight,
        non_manifold_before: before.non_manifold_edges,
        boundary_before: before.boundary_edges,
        ..Default::default()
    };

    if mesh.verts.is_empty() || mesh.faces.is_empty() {
        rep.watertight_after = before.watertight;
        rep.non_manifold_after = before.non_manifold_edges;
        rep.boundary_after = before.boundary_edges;
        return (mesh.clone(), rep);
    }

    // Determine adaptive weld tolerance.
    let bb = mesh.aabb();
    let diag = if bb.is_valid() {
        bb.size().len().max(1e-6)
    } else {
        1.0
    };
    let tol = if opts.weld_tol > 0.0 && opts.weld_tol.is_finite() {
        opts.weld_tol
    } else {
        diag * 1e-6
    };
    let inv_tol = 1.0 / tol.max(1e-12);

    // Stage 1 & 2: Weld finite vertices via 3D spatial hash and sanitize/dedup faces.
    let mut new_verts: Vec<Vec3> = Vec::with_capacity(mesh.verts.len());
    let mut v_remap: Vec<Option<usize>> = vec![None; mesh.verts.len()];
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();

    for (vi, &p) in mesh.verts.iter().enumerate() {
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            continue;
        }
        let gx = (p.x * inv_tol).round() as i64;
        let gy = (p.y * inv_tol).round() as i64;
        let gz = (p.z * inv_tol).round() as i64;
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&(gx + dx, gy + dy, gz + dz)) {
                        for &cand in bucket {
                            if (new_verts[cand] - p).len() <= tol {
                                found = Some(cand);
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
        let mapped = if let Some(idx) = found {
            rep.welded_verts += 1;
            idx
        } else {
            let idx = new_verts.len();
            new_verts.push(p);
            grid.entry((gx, gy, gz)).or_default().push(idx);
            idx
        };
        v_remap[vi] = Some(mapped);
    }

    let mut out = PolyMesh::new();
    out.verts = new_verts;
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    out.pivot = mesh.pivot;
    out.render_meta = mesh.render_meta.clone();
    out.surfaces = mesh.surfaces.clone();
    out.open_surface = mesh.open_surface;

    let area_eps = (diag * diag * 1e-14).max(1e-18);
    let mut seen_faces: HashSet<SmallVec<[usize; 4]>> = HashSet::new();

    for f in &mesh.faces {
        let mut corners = Corners::with_capacity(f.verts.len());
        let mut valid = true;
        for (from, &vi) in f.verts.iter().enumerate() {
            if let Some(vert) = v_remap.get(vi).copied().flatten() {
                corners.push(FaceCorner { vert, from, t: 0.0 });
            } else {
                valid = false;
                break;
            }
        }
        if !valid {
            rep.removed_degenerate_faces += 1;
            continue;
        }
        clean_corners(&mut corners);
        let ring: SmallVec<[usize; 4]> = corners.iter().map(|c| c.vert).collect();
        let unique_cnt = {
            let mut tmp = ring.clone();
            tmp.sort_unstable();
            tmp.dedup();
            tmp.len()
        };
        if ring.len() < 3 || unique_cnt < 3 || face_area_vec(&out.verts, &ring).len() <= area_eps {
            rep.removed_degenerate_faces += 1;
            continue;
        }
        let fkey = canonical_face_key(&ring);
        if !seen_faces.insert(fkey) {
            rep.removed_duplicate_faces += 1;
            continue;
        }
        let fi = out.add_face(ring, f.op_id, None);
        let mut kept = f.clone();
        set_corners(&mut kept, &corners);
        // A wide weld can pull a corner off the exact surface.
        let on_surface = |c: &FaceCorner| (out.verts[c.vert] - mesh.verts[f.verts[c.from]]).len() <= diag * 1e-6;
        if !corners.iter().all(on_surface) {
            kept.surface = None;
        }
        out.faces[fi] = kept;
    }

    // Stage 3: T-junction splitting on open boundary edges.
    let tj_tol = (tol * 4.0).max(diag * 1e-5);
    let mut edge_counts: HashMap<(usize, usize), usize> = HashMap::new();
    for f in &out.faces {
        let n = f.verts.len();
        for i in 0..n {
            *edge_counts
                .entry(undir_edge(f.verts[i], f.verts[(i + 1) % n]))
                .or_insert(0) += 1;
        }
    }
    let mut bnd_verts: Vec<usize> = edge_counts
        .iter()
        .filter(|&(_, &c)| c == 1)
        .flat_map(|(&(a, b), _)| [a, b])
        .collect();
    bnd_verts.sort_unstable();
    bnd_verts.dedup();

    if !bnd_verts.is_empty() {
        for f in &mut out.faces {
            let n = f.verts.len();
            let mut updated = Corners::with_capacity(n);
            let mut changed = false;
            for i in 0..n {
                let a = f.verts[i];
                let b = f.verts[(i + 1) % n];
                updated.push(FaceCorner { vert: a, from: i, t: 0.0 });
                if edge_counts.get(&undir_edge(a, b)).copied().unwrap_or(0) != 1 {
                    continue;
                }
                let pa = out.verts[a];
                let pb = out.verts[b];
                let ab = pb - pa;
                let len2 = ab.len_sq();
                if len2 < tj_tol * tj_tol {
                    continue;
                }
                let mut splits: Vec<(f64, usize)> = Vec::new();
                for &bv in &bnd_verts {
                    if bv == a || bv == b {
                        continue;
                    }
                    let p = out.verts[bv];
                    let t = (p - pa).dot(ab) / len2;
                    if t <= 1e-5 || t >= 1.0 - 1e-5 {
                        continue;
                    }
                    let proj = pa + ab * t;
                    if (p - proj).len() <= tj_tol {
                        splits.push((t, bv));
                    }
                }
                if !splits.is_empty() {
                    splits.sort_shared_by(|x, y| x.0.total_cmp(&y.0));
                    for (t, bv) in splits {
                        if updated.last().map(|c| c.vert) != Some(bv) {
                            updated.push(FaceCorner { vert: bv, from: i, t });
                            rep.split_t_junctions += 1;
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                clean_corners(&mut updated);
                set_corners(f, &updated);
            }
        }
    }

    // Stage 4: Prune excess faces on non-manifold edges (degree > 2), preferring to drop
    // smallest-area fin/interior faces while keeping the outer surface intact.
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (fi, f) in out.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            edge_faces
                .entry(undir_edge(f.verts[i], f.verts[(i + 1) % n]))
                .or_default()
                .push(fi);
        }
    }
    let mut drop_face = vec![false; out.faces.len()];
    let mut nm_edges: Vec<(usize, usize)> = edge_faces
        .iter()
        .filter(|&(_, fs)| fs.len() > 2)
        .map(|(&e, _)| e)
        .collect();
    nm_edges.sort_unstable();
    for e in nm_edges {
        if let Some(fs) = edge_faces.get(&e) {
            let mut live: Vec<usize> = fs.iter().copied().filter(|&fi| !drop_face[fi]).collect();
            if live.len() <= 2 {
                continue;
            }
            // Prefer keeping manifold shell faces (fewest free degree-1 boundary edges) over
            // dangling non-manifold fins; break ties by largest area.
            let free_edge_count = |fi: usize| -> usize {
                let ring = &out.faces[fi].verts;
                let n = ring.len();
                (0..n)
                    .filter(|&i| {
                        let k = undir_edge(ring[i], ring[(i + 1) % n]);
                        edge_faces
                            .get(&k)
                            .is_some_and(|list| list.iter().filter(|&&f| !drop_face[f]).count() <= 1)
                    })
                    .count()
            };
            live.sort_shared_by(|&a, &b| {
                let fa = free_edge_count(a);
                let fb = free_edge_count(b);
                fa.cmp(&fb).then_with(|| {
                    let aa = face_area_vec(&out.verts, &out.faces[a].verts).len();
                    let ab = face_area_vec(&out.verts, &out.faces[b].verts).len();
                    ab.total_cmp(&aa)
                })
            });
            for &fi in &live[2..] {
                drop_face[fi] = true;
                rep.pruned_non_manifold_faces += 1;
            }
        }
    }
    if rep.pruned_non_manifold_faces > 0 {
        let mut kept = Vec::with_capacity(out.faces.len() - rep.pruned_non_manifold_faces);
        for (fi, f) in out.faces.into_iter().enumerate() {
            if !drop_face[fi] {
                kept.push(f);
            }
        }
        out.faces = kept;
    }

    // Stage 5: Connected-component BFS winding propagation & outward shell orientation.
    if opts.fix_winding && !out.faces.is_empty() {
        let loops: Vec<&[usize]> = out.faces.iter().map(|f| f.verts.as_slice()).collect();
        let plan = crate::boundary::compute_best_effort_winding(&loops);
        let mut flip = plan.flip;
        let closed: Vec<Vec<usize>> = plan.components.into_iter().filter(|c| c.closed).map(|c| c.faces).collect();
        // The plan follows the first face of each shell. Follow most of its faces instead, so one
        // reversed face does not hide which way the shell was meant to face.
        for faces in &closed {
            if 2 * faces.iter().filter(|&&fi| flip[fi]).count() > faces.len() {
                faces.iter().for_each(|&fi| flip[fi] = !flip[fi]);
            }
        }
        for (fi, _) in flip.iter().enumerate().filter(|(_, flip)| **flip) {
            out.faces[fi].flip();
        }
        let volume6 = |mesh: &PolyMesh, faces: &[usize]| -> f64 {
            faces
                .iter()
                .flat_map(|&fi| mesh.triangulate_face(fi))
                .map(|[a, b, c]| mesh.verts[a].dot(mesh.verts[b].cross(mesh.verts[c])))
                .sum()
        };
        let mut turn = |mesh: &mut PolyMesh, faces: &[usize]| {
            for &fi in faces {
                mesh.faces[fi].flip();
                flip[fi] = !flip[fi];
            }
        };
        // An inside-out model is turned whole, so that its cavities stay cavities.
        if closed.iter().map(|faces| volume6(&out, faces)).sum::<f64>() < 0.0 {
            closed.iter().for_each(|faces| turn(&mut out, faces));
        }
        // The wall of a sealed cavity faces into it, which is right.
        let cavity_faces: HashSet<usize> = crate::boolean::sealed_cavities(&out).into_iter().flatten().collect();
        for faces in &closed {
            if !faces.iter().all(|fi| cavity_faces.contains(fi)) && volume6(&out, faces) < 0.0 {
                turn(&mut out, faces);
            }
        }
        rep.flipped_faces += flip.iter().filter(|flipped| **flipped).count();
    }

    // Stage 6: Trace open boundary loops and fill with Newell-projected ear-clipping triangles.
    if opts.fill_holes && !out.faces.is_empty() {
        let mut he_counts: HashMap<(usize, usize), usize> = HashMap::new();
        for f in &out.faces {
            let n = f.verts.len();
            for i in 0..n {
                let u = f.verts[i];
                let v = f.verts[(i + 1) % n];
                *he_counts.entry((u, v)).or_insert(0) += 1;
            }
        }
        let mut blocked_edges: HashSet<(usize, usize)> = HashSet::new();
        {
            let mut undir_cnt: HashMap<(usize, usize), usize> = HashMap::new();
            for (&(u, v), &cnt) in &he_counts {
                *undir_cnt.entry(undir_edge(u, v)).or_insert(0) += cnt;
            }
            for (e, cnt) in undir_cnt {
                if cnt >= 2 {
                    blocked_edges.insert(e);
                }
            }
        }
        // Boundary half-edge `(u -> v)` exists without opposite `(v -> u)`.
        // Cap faces must traverse `(v -> u)` so every edge gets opposite half-edges!
        let mut cap_next: HashMap<usize, Vec<usize>> = HashMap::new();
        for (&(u, v), &cnt) in &he_counts {
            if cnt == 1 && !he_counts.contains_key(&(v, u)) {
                cap_next.entry(v).or_default().push(u);
            }
        }

        let mut used_he: HashSet<(usize, usize)> = HashSet::new();
        // Hash order differs from run to run; the patches must not.
        cap_next.values_mut().for_each(|outs| outs.sort_unstable());
        let mut start_keys: Vec<usize> = cap_next.keys().copied().collect();
        start_keys.sort_unstable();
        let mut rings: Vec<Vec<usize>> = Vec::new();

        for start in start_keys {
            let Some(outs) = cap_next.get(&start).cloned() else {
                continue;
            };
            for first_to in outs {
                if !used_he.insert((start, first_to)) {
                    continue;
                }
                let mut loop_vs = vec![start];
                let mut cur = first_to;
                let mut closed = false;
                let mut steps = 0usize;
                while steps < 4096 {
                    steps += 1;
                    if cur == start {
                        closed = true;
                        break;
                    }
                    loop_vs.push(cur);
                    let Some(cands) = cap_next.get(&cur) else {
                        break;
                    };
                    let next_v = cands
                        .iter()
                        .copied()
                        .find(|&nv| !used_he.contains(&(cur, nv)));
                    if let Some(nv) = next_v {
                        used_he.insert((cur, nv));
                        cur = nv;
                    } else {
                        break;
                    }
                }
                if !closed {
                    continue;
                }
                rings.extend(split_at_repeats(&loop_vs));
            }
        }

        let mut budget = FillBudget::default();
        for (ring, islands) in group_islands(&out.verts, rings, &mut budget.pair_steps) {
            let tris = if islands.is_empty() {
                ear_clip_hole_3d(&out.verts, &ring, &blocked_edges)
            } else {
                fill_around_islands(&out.verts, &ring, &islands, &blocked_edges, &mut budget)
            };
            if !tris.is_empty() {
                rep.holes_filled += 1;
                rep.fill_triangles += tris.len();
                for [a, b, c] in tris {
                    blocked_edges.insert(undir_edge(a, b));
                    blocked_edges.insert(undir_edge(b, c));
                    blocked_edges.insert(undir_edge(c, a));
                    out.add_face(SmallVec::from_slice(&[a, b, c]), 0, Some("repaired"));
                }
            }
        }

        // Final outward check if hole filling closed the mesh.
        let post = MeshInvariants::compute(&out);
        if post.boundary_edges == 0 && post.signed_volume < 0.0 {
            out.flip_winding();
        }
    }

    // Compact out any unreferenced vertices left behind by degenerate/pruned faces.
    if !out.verts.is_empty() {
        let mut remap = vec![usize::MAX; out.verts.len()];
        let mut new_verts = Vec::with_capacity(out.verts.len());
        for f in &mut out.faces {
            for vi in &mut f.verts {
                let old = *vi;
                if remap[old] == usize::MAX {
                    remap[old] = new_verts.len();
                    new_verts.push(out.verts[old]);
                }
                *vi = remap[old];
            }
        }
        out.verts = new_verts;
    }

    let after = MeshInvariants::compute(&out);
    rep.watertight_after = after.watertight;
    rep.non_manifold_after = after.non_manifold_edges;
    rep.boundary_after = after.boundary_edges;
    (out, rep)
}

/// How far a patch may stray outside its opening, as a share of the opening's size.
/// The same share as the automatic weld tolerance.
const HOLE_SLACK: f64 = 1e-6;

/// The work one repair may spend on islands, so that a crafted mesh cannot stall it.
struct FillBudget {
    /// Loops and corners looked at to find what lies inside what. Past it, the loops left
    /// are capped each on its own.
    pair_steps: u64,
    /// Corners squared, summed over the openings filled around islands, as clipping costs
    /// about that. An opening past it stays open.
    clip_steps: u64,
    /// See `BRIDGE_SEARCH_BUDGET`.
    bridge_steps: u64,
}

impl Default for FillBudget {
    fn default() -> Self {
        Self { pair_steps: 200_000_000, clip_steps: 1_000_000_000, bridge_steps: BRIDGE_SEARCH_BUDGET }
    }
}

/// Split a boundary loop that passes a vertex more than once into loops that do not, so
/// openings that meet at a corner are filled one by one, as they are when the trace starts
/// at that corner and finds them separately.
fn split_at_repeats(loop_vs: &[usize]) -> Vec<Vec<usize>> {
    let mut rings: Vec<Vec<usize>> = Vec::new();
    let mut path: Vec<usize> = Vec::new();
    let mut at: HashMap<usize, usize> = HashMap::new();
    for &v in loop_vs {
        if let Some(&k) = at.get(&v) {
            let ring = path.split_off(k);
            for u in &ring {
                at.remove(u);
            }
            rings.push(ring);
        }
        at.insert(v, path.len());
        path.push(v);
    }
    rings.push(path);
    rings
}

/// The plane an opening lies in, for working on it in 2D: an outline that turns
/// counter-clockwise about the plane's normal does so in the 2D view too.
struct FlatView {
    origin: Vec3,
    u: Vec3,
    v: Vec3,
    scale: f64,
}

impl FlatView {
    /// `size` is how far the opening reaches from `origin`. The clippers' tolerances are
    /// absolute, so every opening is scaled to the size that suits them.
    fn new(origin: Vec3, n_unit: Vec3, size: f64) -> Self {
        let ref_ax = if n_unit.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let u = n_unit.cross(ref_ax).normalized();
        Self { origin, u, v: n_unit.cross(u), scale: 100.0 / size }
    }

    fn at(&self, p: Vec3) -> (f64, f64) {
        let d = p - self.origin;
        (d.dot(self.u) * self.scale, d.dot(self.v) * self.scale)
    }
}

/// Whether no triangle faces the wrong way by more than `slack`: one that does lies outside
/// the outline, and its height is how far it reaches.
fn all_face_up(pts: &[(f64, f64)], tris: &[[usize; 3]], slack: f64) -> bool {
    tris.iter().all(|&[a, b, c]| {
        let side = |p: usize, q: usize| (pts[p].0 - pts[q].0).hypot(pts[p].1 - pts[q].1);
        let longest = side(a, b).max(side(b, c)).max(side(c, a));
        cross2d(pts[a], pts[b], pts[c]) >= -slack * longest
    })
}

fn uses_blocked_edge(tris: &[[usize; 3]], blocked_edges: &HashSet<(usize, usize)>) -> bool {
    tris.iter().any(|&[a, b, c]| {
        [(a, b), (b, c), (c, a)]
            .iter()
            .any(|&(u, v)| blocked_edges.contains(&undir_edge(u, v)))
    })
}

/// How far the loop reaches from its first vertex.
fn loop_size(verts: &[Vec3], ring: &[usize]) -> f64 {
    ring.iter().map(|&v| (verts[v] - verts[ring[0]]).len()).fold(0.0, f64::max)
}

/// Pair each opening with the islands in it, which its patch must go around.
///
/// An island's loop lies inside the opening, in the same plane, and turns the other way. A
/// loop that turns the same way is an opening of its own, as when one cup stands in another,
/// and so is one out of the plane, as the far end of a tapered tube is. An opening in an
/// island is on its own again.
fn group_islands(
    verts: &[Vec3],
    rings: Vec<Vec<usize>>,
    pair_steps: &mut u64,
) -> Vec<(Vec<usize>, Vec<Vec<usize>>)> {
    if rings.len() < 2 {
        return rings.into_iter().map(|r| (r, Vec::new())).collect();
    }
    let boxes: Vec<Aabb> = rings
        .iter()
        .map(|r| {
            let mut bb = Aabb::empty();
            r.iter().for_each(|&v| bb.include(verts[v]));
            bb
        })
        .collect();
    let normals: Vec<Vec3> = rings.iter().map(|r| face_area_vec(verts, r)).collect();
    let areas: Vec<f64> = normals.iter().map(|n| n.len()).collect();
    let bvh = Bvh4::build(rings.len(), |i| boxes[i], |i| boxes[i].center());
    // An island may sit off the opening's plane by the slack, and so may its box.
    let bounds = &bvh.root_aabb;
    let pad = HOLE_SLACK * bounds.size().len().max(bounds.min.len()).max(bounds.max.len());

    // Whether `inner` lies in the plane of `outer` and inside its outline.
    let holds = |outer: usize, inner: usize| {
        let ring = &rings[outer];
        let (origin, size) = (verts[ring[0]], loop_size(verts, ring));
        let n_unit = normals[outer].normalized();
        // Far from the origin, f32 rounding moves a corner by up to 1e-7 of the distance.
        let slack = HOLE_SLACK * size.max(origin.len());
        let flat = |r: &[usize]| r.iter().all(|&v| (verts[v] - origin).dot(n_unit).abs() <= slack);
        if !flat(&rings[inner]) || !flat(ring) {
            return false;
        }
        let view = FlatView::new(origin, n_unit, size);
        let outline: Vec<(f64, f64)> = ring.iter().map(|&v| view.at(verts[v])).collect();
        // The loops may share corners, but never an edge, so the middle of one is off the outline.
        let probe = (verts[rings[inner][0]] + verts[rings[inner][1]]) * 0.5;
        pt_in_poly_2d(view.at(probe), &outline)
    };

    let mut by_area: Vec<usize> = (0..rings.len()).collect();
    by_area.sort_shared_by(|&a, &b| areas[b].total_cmp(&areas[a]).then(a.cmp(&b)));
    let mut island_of: Vec<Option<usize>> = vec![None; rings.len()];
    let mut near: Vec<u32> = Vec::new();
    for inner in by_area {
        if areas[inner] <= 0.0 {
            continue;
        }
        if *pair_steps == 0 {
            break;
        }
        bvh.query_aabb(&boxes[inner], pad, &mut near);
        *pair_steps = pair_steps.saturating_sub(near.len() as u64);
        near.retain(|&o| {
            areas[o as usize] > areas[inner] && boxes[o as usize].overlaps(&boxes[inner], pad)
        });
        near.sort_shared_by(|&a, &b| areas[a as usize].total_cmp(&areas[b as usize]).then(a.cmp(&b)));
        // Smallest first: the first that holds the loop is the one right around it.
        let around = near.iter().map(|&o| o as usize).find(|&o| {
            let cost = (rings[o].len() + rings[inner].len()) as u64;
            *pair_steps = pair_steps.saturating_sub(cost);
            *pair_steps > 0 && holds(o, inner)
        });
        // Larger loops come first, so whether `around` is itself an island is settled.
        island_of[inner] =
            around.filter(|&o| island_of[o].is_none() && normals[o].dot(normals[inner]) < 0.0);
    }

    let mut islands: Vec<Vec<Vec<usize>>> = vec![Vec::new(); rings.len()];
    for (i, around) in island_of.iter().enumerate() {
        if let Some(o) = *around {
            islands[o].push(rings[i].clone());
        }
    }
    rings
        .into_iter()
        .zip(islands)
        .zip(island_of)
        .filter(|(_, around)| around.is_none())
        .map(|(group, _)| group)
        .collect()
}

/// Walk the edges of an opening and its islands again, so that each loop borders one piece
/// of the ground between them. Loops that share a corner become one there, and islands that
/// cut the opening in two leave a loop for each side.
///
/// The ground lies to the left of every edge, so at a shared corner the walk takes the first
/// edge clockwise from the way it came. Loops hold positions in `pts`.
fn trace_ground(loops: &[Vec<usize>], pts: &[(f64, f64)]) -> Vec<Vec<usize>> {
    let mut leaving: Vec<SmallVec<[usize; 2]>> = vec![SmallVec::new(); pts.len()];
    for r in loops {
        for (i, &v) in r.iter().enumerate() {
            leaving[v].push(r[(i + 1) % r.len()]);
        }
    }
    let mut traced = Vec::new();
    for start in loops.iter().flatten().copied() {
        let Some(mut to) = leaving[start].pop() else {
            continue;
        };
        let first = to;
        let mut from = start;
        let mut walk = vec![start];
        loop {
            let (o, back) = (pts[to], pts[from]);
            let turn = |next: usize| {
                let (d, e) = ((back.0 - o.0, back.1 - o.1), (pts[next].0 - o.0, pts[next].1 - o.1));
                let angle = (d.1 * e.0 - d.0 * e.1).atan2(d.0 * e.0 + d.1 * e.1);
                if angle > 0.0 { angle } else { angle + std::f64::consts::TAU }
            };
            let next = (0..leaving[to].len())
                .map(|k| (k, turn(leaving[to][k])))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            // Back at the start, the walk ends unless another edge there comes first.
            if to == start && next.is_none_or(|(_, angle)| turn(first) <= angle) {
                break;
            }
            // As many edges enter a corner as leave it, so only the start can run out.
            let Some((k, _)) = next else { break };
            walk.push(to);
            from = to;
            to = leaving[from].swap_remove(k);
        }
        traced.push(walk);
    }
    traced
}

/// Triangulate a flat opening around the islands `group_islands` found in it. Empty, which
/// leaves the opening and its islands open, when the clipper finds no patch that covers
/// exactly the ground between, or the budget is spent.
fn fill_around_islands(
    verts: &[Vec3],
    ring: &[usize],
    islands: &[Vec<usize>],
    blocked_edges: &HashSet<(usize, usize)>,
    budget: &mut FillBudget,
) -> Vec<[usize; 3]> {
    let total = (ring.len() + islands.iter().map(Vec::len).sum::<usize>()) as u64;
    let Some(left) = budget.clip_steps.checked_sub(total.saturating_mul(total)) else {
        return Vec::new();
    };
    budget.clip_steps = left;

    // Loops that meet share the corner, so a triangle between its two copies is dropped.
    let size = loop_size(verts, ring);
    let view = FlatView::new(verts[ring[0]], face_area_vec(verts, ring).normalized(), size);
    let mut corners: Vec<usize> = Vec::new();
    let mut position: HashMap<usize, usize> = HashMap::new();
    let mut local = |r: &[usize]| -> Vec<usize> {
        r.iter()
            .map(|&v| {
                *position.entry(v).or_insert_with(|| {
                    corners.push(v);
                    corners.len() - 1
                })
            })
            .collect()
    };
    let mut loops = vec![local(ring)];
    loops.extend(islands.iter().map(|r| local(r)));
    let pts: Vec<(f64, f64)> = corners.iter().map(|&v| view.at(verts[v])).collect();
    let points = |r: &[usize]| -> Vec<(f64, f64)> { r.iter().map(|&i| pts[i]).collect() };

    // The ground is to the left, so a loop around a piece of it has a positive area and a
    // loop around an island in that piece a negative one, which subtracts below.
    let traced = trace_ground(&loops, &pts).into_iter().map(|r| (points(&r), r));
    let (mut outlines, mut holes): (Vec<HoleLoop2d>, Vec<HoleLoop2d>) =
        traced.partition(|(p, _)| poly_area_2d(p) > 0.0);
    // Smallest first: a piece ringed by islands lies inside the outline of the piece around it.
    outlines.sort_shared_by(|a, b| poly_area_2d(&a.0).total_cmp(&poly_area_2d(&b.0)));
    let reach = size * view.scale;
    let mut tris = Vec::new();
    for (outline_pts, outline) in &outlines {
        // A loop that is still apart shares no corner, so any corner of it tells.
        let (inside, rest): (Vec<HoleLoop2d>, Vec<HoleLoop2d>) =
            holes.into_iter().partition(|(p, _)| pt_in_poly_2d(p[0], outline_pts));
        holes = rest;
        let piece = triangulate_polygon_with_holes_2d(outline_pts, outline, &inside, &mut budget.bridge_steps);
        let gap = poly_area_2d(outline_pts) + inside.iter().map(|(p, _)| poly_area_2d(p)).sum::<f64>();
        let covered: f64 = piece.iter().map(|&[a, b, c]| cross2d(pts[a], pts[b], pts[c]) * 0.5).sum();
        if !all_face_up(&pts, &piece, HOLE_SLACK * reach) || (covered - gap).abs() > HOLE_SLACK * reach * reach {
            return Vec::new();
        }
        tris.extend(piece);
    }
    if !holes.is_empty() {
        return Vec::new();
    }
    let tris: Vec<[usize; 3]> = tris.into_iter().map(|t| t.map(|i| corners[i])).collect();
    if uses_blocked_edge(&tris, blocked_edges) {
        return Vec::new();
    }
    tris
}

/// Triangulate a 3D hole boundary loop, which passes no vertex twice, by projecting onto its Newell best-fit plane
/// and running ear-clipping while refusing diagonals that already exist as degree >= 2 edges
/// (preventing hole-capping from introducing non-manifold edges).
///
/// Empty when no such patch is found that stays inside the outline seen in that plane: the
/// caller then leaves the hole open and the report counts its edges.
fn ear_clip_hole_3d(
    verts: &[Vec3],
    loop_vs: &[usize],
    blocked_edges: &HashSet<(usize, usize)>,
) -> Vec<[usize; 3]> {
    let n = loop_vs.len();
    if n < 3 {
        return Vec::new();
    }

    // Measured from the loop's first vertex, so a loop far from the origin keeps its precision.
    let origin = verts[loop_vs[0]];
    let pts3: Vec<Vec3> = loop_vs.iter().map(|&v| verts[v] - origin).collect();
    let size = pts3.iter().map(|p| p.len()).fold(0.0, f64::max);

    let normal = face_area_vec(verts, loop_vs);
    let all: Vec<usize> = (0..n).collect();
    let patch = if n == 3 {
        Some(fan(&all))
    } else if normal.len() <= 1e-12 * size * size {
        // No plane to project onto: a slit with no width, or an outline crossing itself.
        is_slit(&pts3, &all, size).then(|| fan(&all))
    } else {
        let view = FlatView::new(origin, normal.normalized(), size);
        let pts: Vec<(f64, f64)> = loop_vs.iter().map(|&v| view.at(verts[v])).collect();
        let inside = |tris: &[[usize; 3]]| all_face_up(&pts, tris, HOLE_SLACK * size * view.scale);

        let (mut tris, rem) = clip_shortest_ears(&pts, verts, loop_vs, blocked_edges);
        if rem.len() == 3 || is_slit(&pts3, &rem, size) {
            tris.extend(fan(&rem));
        } else {
            tris.clear();
        }
        if tris.is_empty() || !inside(&tris) {
            // Stuck: ear_clip_2d can also split the outline along an inside diagonal.
            tris = ear_clip_2d(&pts, &all);
        }
        inside(&tris).then_some(tris)
    };

    let tris: Vec<[usize; 3]> = patch
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.map(|i| loop_vs[i]))
        .collect();
    if uses_blocked_edge(&tris, blocked_edges) {
        return Vec::new();
    }
    tris
}

/// Triangles from the first corner of `ring` to each edge not touching it.
fn fan(ring: &[usize]) -> Vec<[usize; 3]> {
    (1..ring.len().saturating_sub(1))
        .map(|i| [ring[0], ring[i], ring[i + 1]])
        .collect()
}

/// Whether the `ring` corners of a loop of the given size all lie on one line, within
/// `HOLE_SLACK`: any patch over them then has no width to stick out by.
fn is_slit(pts: &[Vec3], ring: &[usize], size: f64) -> bool {
    let a = pts[ring[0]];
    let far = ring
        .iter()
        .map(|&i| pts[i] - a)
        .fold(Vec3::ZERO, |best, d| if d.len_sq() > best.len_sq() { d } else { best });
    let len = far.len();
    ring.iter()
        .all(|&i| (pts[i] - a).cross(far).len() <= HOLE_SLACK * size * len)
}

/// Cut ears from a loop, the one with the shortest diagonal first (to avoid skinny sliver
/// caps), until three corners remain or no ear is left. Returns the triangles and the
/// corners left, both as positions in the loop.
///
/// Cutting only ever removes corners, so a corner blocked by a point inside its triangle
/// is looked at again only once that point is cut, and its scan resumes there. The whole
/// loop costs O(n^2), with no step budget needed.
fn clip_shortest_ears(
    pts: &[(f64, f64)],
    verts: &[Vec3],
    loop_vs: &[usize],
    blocked_edges: &HashSet<(usize, usize)>,
) -> (Vec<[usize; 3]>, Vec<usize>) {
    /// What is known of a corner's triangle; `Scan(j)` still has to check points from `j` on.
    #[derive(Clone, Copy)]
    enum Corner {
        Scan(usize),
        HeldBy(usize),
        NotEar,
        Ear(f64),
    }
    let n = pts.len();
    let mut rem: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity(n - 2);
    let mut present = vec![true; n];
    let mut corners = vec![Corner::Scan(0); n];

    while rem.len() > 3 {
        let m = rem.len();
        let mut best: Option<(usize, f64)> = None;
        for i in 0..m {
            let (p, c, x) = (rem[(i + m - 1) % m], rem[i], rem[(i + 1) % m]);
            if let Corner::Scan(from) = corners[c] {
                let (vp, vx) = (loop_vs[p], loop_vs[x]);
                corners[c] = if cross2d(pts[p], pts[c], pts[x]) <= 1e-12
                    || blocked_edges.contains(&undir_edge(vp, vx))
                {
                    Corner::NotEar
                } else {
                    let holder = (from..n).find(|&j| {
                        present[j]
                            && ![p, c, x].contains(&j)
                            && pt_in_tri_2d(pts[j], pts[p], pts[c], pts[x])
                    });
                    match holder {
                        Some(j) => Corner::HeldBy(j),
                        None => Corner::Ear((verts[vx] - verts[vp]).len()),
                    }
                };
            }
            if let Corner::Ear(diagonal) = corners[c] {
                if best.is_none_or(|(_, shortest)| diagonal < shortest) {
                    best = Some((i, diagonal));
                }
            }
        }
        let Some((i, _)) = best else { break };
        let (p, c, x) = (rem[(i + m - 1) % m], rem[i], rem[(i + 1) % m]);
        tris.push([p, c, x]);
        rem.remove(i);
        present[c] = false;
        for state in &mut corners {
            if matches!(state, Corner::HeldBy(j) if *j == c) {
                *state = Corner::Scan(c + 1);
            }
        }
        corners[p] = Corner::Scan(0);
        corners[x] = Corner::Scan(0);
    }
    (tris, rem)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Area the triangles cover seen along z, counting any overlap twice.
    fn covered_xy(verts: &[Vec3], tris: &[[usize; 3]]) -> f64 {
        tris.iter()
            .map(|&[a, b, c]| {
                let (a, b, c) = (verts[a], verts[b], verts[c]);
                ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() * 0.5
            })
            .sum()
    }

    fn flat(pts: &[(f64, f64)]) -> Vec<Vec3> {
        pts.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect()
    }

    // FORMA-0051: an arrowhead opening has one diagonal inside it. When another part
    // already uses that edge, the opening must stay open, not get a patch that sticks out.
    #[test]
    fn hole_fill_never_leaves_the_opening() {
        let mut m = PolyMesh::new();
        m.verts = flat(&[(0.0, 3.0), (-2.0, -2.0), (0.0, 0.0), (2.0, -2.0)]);
        for i in 0..4 {
            let p = m.verts[i];
            m.verts.push(Vec3::new(p.x, p.y, -1.0));
        }
        m.verts.push(Vec3::new(-0.1, 1.0, -0.5));
        m.verts.push(Vec3::new(0.1, 1.0, -0.5));
        for i in 0..4 {
            let j = (i + 1) % 4;
            m.add_face(SmallVec::from_slice(&[i + 4, j + 4, j, i]), 0, None);
        }
        m.add_face(SmallVec::from_slice(&[7, 6, 5, 4]), 0, None);
        // A closed sliver on the arrowhead's one inside diagonal, 0-2.
        for f in [[0, 2, 8], [2, 0, 9], [0, 8, 9], [2, 9, 8]] {
            m.add_face(SmallVec::from_slice(&f), 0, None);
        }
        let (healed, rep) = repair_mesh(&m, &RepairOptions::default());
        let patch: Vec<[usize; 3]> = healed.faces[healed.faces.len() - rep.fill_triangles..]
            .iter()
            .map(|f| [f.verts[0], f.verts[1], f.verts[2]])
            .collect();
        let area = covered_xy(&healed.verts, &patch);
        assert!(area <= 6.0 + 1e-9, "patch covers {area}, the opening is 6");
        assert_eq!((rep.holes_filled, rep.boundary_after), (0, 4), "{rep:?}");
    }

    // FORMA-0051: an outline that crosses itself has no patch that stays inside it.
    #[test]
    fn hole_fill_refuses_a_crossed_outline() {
        let bow_tie = flat(&[(0.0, 0.0), (1.0, 1.0), (1.0, 0.0), (0.0, 1.0)]);
        let uneven = flat(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 1.0)]);
        for verts in [bow_tie, uneven] {
            let tris = ear_clip_hole_3d(&verts, &[0, 1, 2, 3], &HashSet::new());
            assert!(tris.is_empty(), "{verts:?} got {tris:?}");
        }
    }

    // An edge that already has two faces must not get a third, in a three-corner hole too.
    #[test]
    fn hole_fill_never_reuses_a_full_edge() {
        let verts = flat(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]);
        let blocked = HashSet::from([(0, 1)]);
        assert!(ear_clip_hole_3d(&verts, &[0, 1, 2], &blocked).is_empty());
        assert_eq!(ear_clip_hole_3d(&verts, &[0, 1, 2], &HashSet::new()), [[0, 1, 2]]);
    }

    // Two openings that meet at a corner trace as one loop through that corner twice.
    #[test]
    fn hole_fill_handles_openings_that_touch_at_a_corner() {
        let verts = flat(&[
            (0.0, 0.0), (2.0, -1.0), (3.0, 0.5), (2.0, 1.0), (-2.0, 1.0), (-3.0, 0.0), (-2.0, -1.5),
        ]);
        let rings = split_at_repeats(&[1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(rings, [vec![0, 4, 5, 6], vec![1, 2, 3, 0]]);
        for ring in &rings {
            assert_eq!(ear_clip_hole_3d(&verts, ring, &HashSet::new()).len(), 2);
        }
    }

    /// A block one deep with n x n cells on top, less the cells for which `open` is true.
    fn block_missing(n: usize, open: impl Fn(usize, usize) -> bool) -> PolyMesh {
        let row = n + 1;
        let mut m = PolyMesh::new();
        for z in [0.0, -1.0] {
            for y in 0..row {
                for x in 0..row {
                    m.verts.push(Vec3::new(x as f64, y as f64, z));
                }
            }
        }
        let at = |x: usize, y: usize| y * row + x;
        let below = row * row;
        for y in 0..n {
            for x in 0..n {
                let cell = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
                if !open(x, y) {
                    m.add_face(SmallVec::from_slice(&cell), 0, None);
                }
                let mut under = cell.map(|v| v + below);
                under.reverse();
                m.add_face(SmallVec::from_slice(&under), 0, None);
            }
        }
        for i in 0..n {
            for (a, b) in [
                (at(i, 0), at(i + 1, 0)),
                (at(n, i), at(n, i + 1)),
                (at(i + 1, n), at(i, n)),
                (at(0, i + 1), at(0, i)),
            ] {
                m.add_face(SmallVec::from_slice(&[a + below, b + below, b, a]), 0, None);
            }
        }
        m
    }

    /// Walls of a square tube without its ends, narrowing from `w0` at `z0` to `w1` at `z1`.
    /// `inward` turns its faces to the middle, as in a bore.
    fn square_walls(m: &mut PolyMesh, (w0, z0): (f64, f64), (w1, z1): (f64, f64), inward: bool) {
        let base = m.verts.len();
        for (w, z) in [(w0, z0), (w1, z1)] {
            for (x, y) in [(-w, -w), (w, -w), (w, w), (-w, w)] {
                m.verts.push(Vec3::new(x, y, z));
            }
        }
        for i in 0..4 {
            let j = (i + 1) % 4;
            let mut wall = [i, j, j + 4, i + 4].map(|v| v + base);
            if inward {
                wall.reverse();
            }
            m.add_face(SmallVec::from_slice(&wall), 0, None);
        }
    }

    /// Area of the faces repair added, seen along z.
    fn patch_area(healed: &PolyMesh, rep: &RepairReport) -> f64 {
        let patch: Vec<[usize; 3]> = healed.faces[healed.faces.len() - rep.fill_triangles..]
            .iter()
            .map(|f| [f.verts[0], f.verts[1], f.verts[2]])
            .collect();
        covered_xy(&healed.verts, &patch)
    }

    // FORMA-0052: an island inside an opening is a hole in the patch. Capping the opening
    // and the island each on its own covers the island twice.
    #[test]
    fn repair_fills_around_an_island() {
        // A ring of cells is missing, and the cell (2, 2) in its middle is loose.
        let m = block_missing(5, |x, y| {
            (1..4).contains(&x) && (1..4).contains(&y) && (x, y) != (2, 2)
        });
        let (healed, rep) = repair_mesh(&m, &RepairOptions::default());
        let area = patch_area(&healed, &rep);
        assert!((area - 8.0).abs() < 1e-9, "patch covers {area}, the gap is 8: {rep:?}");
        assert_eq!((rep.boundary_before, rep.holes_filled), (16, 1), "{rep:?}");
        assert!(rep.watertight_after, "{rep:?}");
    }

    // FORMA-0052: every way to leave loose cells in a gap: islands that meet the rim or each
    // other at a corner, several islands, and islands with openings of their own.
    #[test]
    fn repair_fills_around_every_layout_of_islands() {
        // All of them in a 2x2 and a 3x3 gap. In the 4x4 one a loose cell meets the rim at all
        // four corners; every 4x4 layout passes too, but takes half a minute.
        for (n, layouts) in [(4, 0..0b1111), (5, 0..0b1_1111_1111), (6, 0b1_1011_0100_1011..0b1_1011_0100_1100)] {
            let inner = n - 2;
            for kept in layouts {
                let m = block_missing(n, |x, y| {
                    let gap = 1..n - 1;
                    gap.contains(&x) && gap.contains(&y) && kept >> ((y - 1) * inner + x - 1) & 1 == 0
                });
                let gap = (inner * inner) as f64 - f64::from(u32::count_ones(kept));
                let (healed, rep) = repair_mesh(&m, &RepairOptions::default());
                let area = patch_area(&healed, &rep);
                let repeats = |f: &Face| (0..f.verts.len()).any(|k| f.verts[k] == f.verts[(k + 1) % f.verts.len()]);
                let whole = !healed.faces.iter().any(repeats);
                assert!(
                    (area - gap).abs() < 1e-9 && rep.watertight_after && rep.non_manifold_after == 0 && whole,
                    "{inner}x{inner} gap, cells {kept:#b} kept: patch covers {area}, not {gap}: {rep:?}"
                );
            }
        }
    }

    // An opening whose pieces lie one inside another: islands that touch at their corners
    // make a closed ring, with one more island in the piece it encloses.
    #[test]
    fn repair_fills_an_opening_ringed_by_islands() {
        let m = block_missing(11, |x, y| {
            let far = x.abs_diff(5) + y.abs_diff(5);
            (1..10).contains(&x) && (1..10).contains(&y) && far != 3 && far != 0
        });
        let (healed, rep) = repair_mesh(&m, &RepairOptions::default());
        assert!(rep.watertight_after, "{rep:?}");
        assert!((patch_area(&healed, &rep) - 68.0).abs() < 1e-9, "{rep:?}");
    }

    // Two islands that meet at the corner a bridge to them starts from.
    #[test]
    fn island_fill_bridges_to_islands_that_meet() {
        let mut verts = flat(&[(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)]);
        verts.extend(flat(&[(0.0, 1.0), (-0.5, -1.0), (-2.0, -1.0), (2.0, -1.0), (0.5, -1.0)]));
        let (a, b) = (vec![4, 5, 6], vec![4, 7, 8]);
        for islands in [[a.clone(), b.clone()], [b, a]] {
            let budget = &mut FillBudget::default();
            let tris = fill_around_islands(&verts, &[0, 1, 2, 3], &islands, &HashSet::new(), budget);
            assert!((covered_xy(&verts, &tris) - 61.0).abs() < 1e-9, "{islands:?}: {tris:?}");
        }
    }

    // Slanted, away from the origin, large, and rounded to f32 as an STL file is.
    #[test]
    fn repair_fills_around_an_island_on_rounded_slanted_parts() {
        let block = block_missing(5, |x, y| {
            (1..4).contains(&x) && (1..4).contains(&y) && (x, y) != (2, 2)
        });
        let mut missed = Vec::new();
        for (scale, away) in [(0.5, 60.0), (1.0, 60.0), (1000.0, 0.0), (1000.0, 5000.0)] {
            for step in 0..60 {
                let z_ax = Vec3::new((step as f64).sin(), (step as f64 * 1.7).cos(), 0.6).normalized();
                let x_ax = z_ax.cross(Vec3::new(0.3, 0.2, 1.0)).normalized();
                let y_ax = z_ax.cross(x_ax);
                let mut m = block.clone();
                for v in &mut m.verts {
                    let p = (x_ax * v.x + y_ax * v.y + z_ax * v.z) * scale + Vec3::splat(away);
                    *v = Vec3::new(f64::from(p.x as f32), f64::from(p.y as f32), f64::from(p.z as f32));
                }
                let (_, rep) = repair_mesh(&m, &RepairOptions::default());
                if rep.holes_filled != 1 || !rep.watertight_after {
                    missed.push((scale, away, step));
                }
            }
        }
        assert!(missed.is_empty(), "{} missed: {missed:?}", missed.len());
    }

    // An island a rounding error off the opening's plane is still an island.
    #[test]
    fn repair_fills_around_an_island_a_hair_off_the_plane() {
        let mut m = block_missing(5, |x, y| {
            (1..4).contains(&x) && (1..4).contains(&y) && (x, y) != (2, 2)
        });
        for v in [14, 15, 20, 21] {
            m.verts[v].z = 2e-6;
        }
        let (_, rep) = repair_mesh(&m, &RepairOptions::default());
        assert_eq!((rep.holes_filled, rep.watertight_after), (1, true), "{rep:?}");
    }

    /// Square loops of half-width `w` around `(x, y, z)`, turning clockwise where `island`.
    fn square_loops(squares: &[(f64, f64, f64, f64, bool)]) -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let (mut verts, mut rings) = (Vec::new(), Vec::new());
        for &(x, y, z, w, island) in squares {
            let mut ring: Vec<usize> = (verts.len()..verts.len() + 4).collect();
            for (dx, dy) in [(-w, -w), (w, -w), (w, w), (-w, w)] {
                verts.push(Vec3::new(x + dx, y + dy, z));
            }
            if island {
                ring.reverse();
            }
            rings.push(ring);
        }
        (verts, rings)
    }

    // Finding islands must not compare every loop with every other, and stops at its budget.
    #[test]
    fn island_search_work_is_bounded() {
        let mut spread = Vec::new();
        for i in 0..1600 {
            let (x, y) = ((i % 40) as f64 * 5.0, (i / 40) as f64 * 5.0);
            spread.extend([(x, y, 0.0, 2.0, false), (x, y, 0.0, 1.0, true)]);
        }
        let (verts, rings) = square_loops(&spread);
        let mut steps = 1_000_000;
        let groups = group_islands(&verts, rings, &mut steps);
        assert!(steps > 0, "3200 loops cost more than 1,000,000 steps");
        assert_eq!(groups.len(), 1600);
        assert!(groups.iter().all(|(_, islands)| islands.len() == 1));

        // Out of steps, the loops left are openings of their own, and none is lost.
        let (verts, rings) = square_loops(&spread);
        let mut steps = 1000;
        let groups = group_islands(&verts, rings, &mut steps);
        assert_eq!(steps, 0);
        assert!(groups.len() > 1600);
        assert_eq!(groups.iter().map(|(_, islands)| 1 + islands.len()).sum::<usize>(), 3200);
    }

    // An opening with more corners than the budget allows stays open.
    #[test]
    fn island_fill_stops_at_its_budget() {
        let (verts, rings) = square_loops(&[(0.0, 0.0, 0.0, 2.0, false), (0.0, 0.0, 0.0, 1.0, true)]);
        for (clip_steps, tris) in [(63, 0), (64, 8)] {
            let mut budget = FillBudget { clip_steps, ..FillBudget::default() };
            let filled = fill_around_islands(&verts, &rings[0], &rings[1..], &HashSet::new(), &mut budget);
            assert_eq!(filled.len(), tris);
        }
    }

    #[test]
    fn repair_keeps_what_faces_carry() {
        // One face of a cylinder's wall is wound backwards, and one end is split along an edge the
        // wall does not share.
        let mut m = crate::primitives::make_cylinder(2.0, 4.0, 16, 7);
        for f in &mut m.faces {
            let at = |&v: &usize| m.verts[v];
            f.uvs = f.verts.iter().map(|v| [at(v).x as f32, at(v).z as f32]).collect();
            f.colors = f.verts.iter().map(|v| [at(v).z as f32, 0.0, 0.0, 1.0]).collect();
        }
        let upright = |m: &PolyMesh, fi: usize| m.face_normal(fi).z.abs() < 0.5;
        let wall = (0..m.faces.len()).find(|&fi| upright(&m, fi)).expect("a wall face");
        assert!(m.faces[wall].surface.is_some());
        m.faces[wall].flip();
        let cap = (0..m.faces.len()).find(|&fi| !upright(&m, fi)).expect("an end face");
        let (a, b) = (m.faces[cap].verts[0], m.faces[cap].verts[1]);
        let mid = m.add_vert((m.verts[a] + m.verts[b]) * 0.5);
        let end = &mut m.faces[cap];
        end.verts.insert(1, mid);
        let (uv, color) = (end.uvs[0], end.colors[0]);
        let next = end.uvs[1];
        end.uvs.insert(1, [(uv[0] + next[0]) * 0.5, uv[1]]);
        end.colors.insert(1, color);

        let (healed, rep) = repair_mesh(&m, &RepairOptions::default());
        assert!(rep.watertight_after && rep.flipped_faces == 1 && rep.split_t_junctions == 1, "{rep:?}");
        assert_eq!(healed.surfaces.len(), m.surfaces.len());
        let walls = |m: &PolyMesh| m.faces.iter().filter(|f| f.surface.is_some_and(|s| s.same_sense)).count();
        assert_eq!(walls(&healed), walls(&m) + 1, "every wall face keeps its exact surface, facing out");
        for f in &healed.faces {
            assert_eq!(f.op_id, 7);
            assert_eq!((f.uvs.len(), f.colors.len()), (f.verts.len(), f.verts.len()));
            for ((&v, uv), color) in f.verts.iter().zip(&f.uvs).zip(&f.colors) {
                let p = healed.verts[v];
                assert!((uv[0] - p.x as f32).abs() < 1e-5 && (uv[1] - p.z as f32).abs() < 1e-5, "{uv:?} at {p:?}");
                assert!((color[0] - p.z as f32).abs() < 1e-5, "{color:?} at {p:?}");
            }
        }
    }

    // FORMA-0052: a pipe without its two end faces gets ring-shaped ends, not a plug.
    #[test]
    fn repair_keeps_the_bore_of_a_pipe_open() {
        let mut m = PolyMesh::new();
        square_walls(&mut m, (2.0, 0.0), (2.0, 5.0), false);
        square_walls(&mut m, (1.0, 0.0), (1.0, 5.0), true);
        let (healed, rep) = repair_mesh(&m, &RepairOptions::default());
        let area = patch_area(&healed, &rep);
        assert!((area - 24.0).abs() < 1e-9, "patches cover {area}, the ends are 24: {rep:?}");
        assert!(rep.watertight_after && rep.holes_filled == 2, "{rep:?}");
    }

    // Not islands: the small end of a tapered tube, and a tube standing inside another.
    #[test]
    fn repair_caps_openings_that_only_look_nested() {
        let mut taper = PolyMesh::new();
        square_walls(&mut taper, (2.0, 0.0), (1.0, 5.0), false);
        let mut nested = PolyMesh::new();
        square_walls(&mut nested, (2.0, 0.0), (2.0, 5.0), false);
        square_walls(&mut nested, (1.0, 0.0), (1.0, 5.0), false);
        for (m, holes) in [(taper, 2), (nested, 4)] {
            let (_, rep) = repair_mesh(&m, &RepairOptions::default());
            assert_eq!((rep.holes_filled, rep.fill_triangles), (holes, 2 * holes), "{rep:?}");
            assert!(rep.watertight_after, "{rep:?}");
        }
    }

    // End to end: a plate with two square openings that share a corner is closed.
    #[test]
    fn repair_closes_openings_that_touch_at_a_corner() {
        let m = block_missing(4, |x, y| (x, y) == (1, 1) || (x, y) == (2, 2));
        let (_, rep) = repair_mesh(&m, &RepairOptions::default());
        assert_eq!((rep.boundary_before, rep.holes_filled, rep.fill_triangles), (8, 2, 4), "{rep:?}");
        assert!(rep.watertight_after, "{rep:?}");
    }

    // A slit with no area is still closed: its patch has nothing to stick out of.
    #[test]
    fn hole_fill_closes_a_flat_slit() {
        let verts = flat(&[(0.0, 0.0), (1.0, 0.0), (3.0, 0.0), (2.0, 0.0)]);
        let tris = ear_clip_hole_3d(&verts, &[0, 1, 2, 3], &HashSet::new());
        assert_eq!(tris.len(), 2);
    }

    // One reversed face, on either wall, or a model that is inside out, does not fill the cavity.
    #[test]
    fn a_sealed_cavity_survives_wrong_winding() {
        let outer = crate::primitives::make_box(4.0, 4.0, 4.0, 1);
        let mut hollow = outer.clone();
        let mut inner = crate::primitives::make_box(2.0, 2.0, 2.0, 1);
        inner.faces.iter_mut().for_each(|f| f.verts.reverse());
        hollow.append_mesh(&inner);
        for wrong in [vec![0], vec![outer.faces.len()], (0..hollow.faces.len()).collect::<Vec<_>>()] {
            let mut mesh = hollow.clone();
            wrong.iter().for_each(|&fi| mesh.faces[fi].verts.reverse());
            let (fixed, _) = repair_mesh(&mesh, &RepairOptions::default());
            let volume = crate::invariants::MeshInvariants::compute(&fixed).volume;
            assert!((volume - 56.0).abs() < 1e-9, "faces {wrong:?} reversed: volume {volume}");
        }
    }

    // A hole far smaller than the clippers' tolerances, far from the origin, still fills exactly.
    #[test]
    fn hole_fill_covers_a_tiny_far_hole() {
        let s = 1e-6;
        let verts: Vec<Vec3> = [(0.0, 3.0), (-2.0, -2.0), (0.0, 0.0), (2.0, -2.0)]
            .iter()
            .map(|&(x, y)| Vec3::new(50.0 + x * s, 50.0 + y * s, 0.0))
            .collect();
        let tris = ear_clip_hole_3d(&verts, &[0, 1, 2, 3], &HashSet::new());
        let area = covered_xy(&verts, &tris) / (s * s);
        assert!((area - 6.0).abs() < 1e-6, "patch covers {area}, the opening is 6");
    }

    // FORMA-0051: the longest loop the tracer returns must not cost n^3.
    #[test]
    fn hole_fill_is_quick_on_a_long_outline() {
        let n = 4096;
        let verts: Vec<Vec3> = (0..n)
            .map(|i| {
                let t = std::f64::consts::TAU * i as f64 / n as f64;
                Vec3::new(100.0 * t.cos(), 100.0 * t.sin(), 0.0)
            })
            .collect();
        let loop_vs: Vec<usize> = (0..n).collect();
        let start = std::time::Instant::now();
        let tris = ear_clip_hole_3d(&verts, &loop_vs, &HashSet::new());
        let elapsed = start.elapsed();
        assert_eq!(tris.len(), n - 2);
        assert!(elapsed.as_secs_f64() < 5.0, "{n} points took {elapsed:?}");
    }
}
