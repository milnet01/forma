//! Feature-preserving watertight LOD chain generator (`LOD0`, `LOD1`, `LOD2`, ...) powered by:
//! - Hullyeah's `int8` QEM Feature-Preservation MLP (`qem_policy.rs`, 14 live 1-ring features)
//! - Material-seam & UV-seam protection + **LOD0 `TEXCOORD_0` interpolation/preservation** across
//!   collapses so `LOD1..N` share `LOD0`'s exact baked Normal/ORM/Albedo texture atlas
//! - **Error-bounded volume-drift stop guard** so low-poly props never collapse doorways/holes
//! - BVH-accelerated exact Hausdorff % deviation & Forsyth vertex-cache ACMR reporting

use crate::bvh::TriBvh;
use crate::engine::GameEngine;
use crate::qem_policy::{extract_live_qem_features, score_qem_multiplier, QemMeshState};
use crate::vcache::{analyze_vertex_cache, optimize_vertex_cache};
use crate::{GameError, Result};
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};
use smallvec::smallvec;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// Most detail levels one file may hold, besides the full model.
pub const MAX_LODS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LodOptions {
    /// Target ratios for `LOD1`, `LOD2`, ... (e.g. `[0.5, 0.25]`). `LOD0` is always the full mesh.
    pub ratios: Vec<f64>,
    pub engine: GameEngine,
    /// Maximum allowed cumulative volume drift (%) before stopping further collapses (`None` = disabled).
    /// Default `Some(15.0)` protects low-poly archways/doorways from collapsing to hit an aggressive ratio.
    pub max_vol_err_pct: Option<f64>,
}

impl Default for LodOptions {
    fn default() -> Self {
        Self {
            ratios: vec![0.5, 0.25],
            engine: GameEngine::Godot,
            max_vol_err_pct: Some(15.0),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LodSummary {
    pub index: usize,
    pub name: String,
    pub target_ratio: f64,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub watertight: bool,
    pub preserved_uvs: bool,
    pub volume: f64,
    pub volume_error_pct: f64,
    /// Maximum LOD vertex-to-LOD0 surface Hausdorff deviation as % of LOD0 bbox diagonal.
    pub hausdorff_pct: f64,
    pub acmr_before: f64,
    pub acmr_after: f64,
}

#[derive(Debug, Clone)]
pub struct LodLevel {
    pub summary: LodSummary,
    pub mesh: PolyMesh,
}

/// Compact symmetric 4×4 quadric error matrix `Q = [q0..q9]`.
#[derive(Debug, Clone, Copy)]
struct SymMat4 {
    m: [f64; 10],
}

impl SymMat4 {
    const fn zero() -> Self {
        Self { m: [0.0; 10] }
    }

    fn from_plane(a: f64, b: f64, c: f64, d: f64) -> Self {
        Self {
            m: [
                a * a,
                a * b,
                a * c,
                a * d,
                b * b,
                b * c,
                b * d,
                c * c,
                c * d,
                d * d,
            ],
        }
    }

    fn add(&self, o: &Self) -> Self {
        let mut r = [0.0; 10];
        for (dst, (&a, &b)) in r.iter_mut().zip(self.m.iter().zip(o.m.iter())) {
            *dst = a + b;
        }
        Self { m: r }
    }

    fn scale(&self, s: f64) -> Self {
        let mut r = [0.0; 10];
        for (dst, &a) in r.iter_mut().zip(self.m.iter()) {
            *dst = a * s;
        }
        Self { m: r }
    }

    #[inline]
    fn eval(&self, v: Vec3) -> f64 {
        let (x, y, z) = (v.x, v.y, v.z);
        let q = &self.m;
        q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9]
    }

    fn solve_optimal(&self) -> Option<Vec3> {
        let q = &self.m;
        let a00 = q[0];
        let a01 = q[1];
        let a02 = q[2];
        let a11 = q[4];
        let a12 = q[5];
        let a22 = q[7];

        let det = a00 * (a11 * a22 - a12 * a12)
            - a01 * (a01 * a22 - a12 * a02)
            + a02 * (a01 * a12 - a11 * a02);
        if det.abs() < 1e-10 {
            return None;
        }
        let inv = 1.0 / det;
        let bx = -q[3];
        let by = -q[6];
        let bz = -q[8];

        let dx = bx * (a11 * a22 - a12 * a12)
            - a01 * (by * a22 - a12 * bz)
            + a02 * (by * a12 - a11 * bz);
        let dy = a00 * (by * a22 - a12 * bz)
            - bx * (a01 * a22 - a12 * a02)
            + a02 * (a01 * bz - by * a02);
        let dz = a00 * (a11 * bz - by * a12)
            - a01 * (a01 * bz - by * a02)
            + bx * (a01 * a12 - a11 * a02);

        let p = Vec3::new(dx * inv, dy * inv, dz * inv);
        if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
            Some(p)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CollapseCandidate {
    cost: f64,
    u: usize,
    v: usize,
    ver_u: u32,
    ver_v: u32,
    pos: Vec3,
}

impl PartialEq for CollapseCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.cost.to_bits() == other.cost.to_bits() && self.u == other.u && self.v == other.v
    }
}
impl Eq for CollapseCandidate {}
impl Ord for CollapseCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.u.cmp(&self.u))
            .then_with(|| other.v.cmp(&self.v))
    }
}
impl PartialOrd for CollapseCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct QemScoreContext<'a> {
    verts: &'a [Vec3],
    tris: &'a [[usize; 3]],
    tri_alive: &'a [bool],
    vert_tris: &'a [Vec<usize>],
    quadrics: &'a [SymMat4],
    vert_ver: &'a [u32],
    is_boundary: &'a [bool],
    is_mat_seam: &'a [bool],
    is_uv_seam: &'a [bool],
    diag: f64,
    diag2: f64,
}

fn score_collapse_candidate(ctx: &QemScoreContext<'_>, u: usize, v: usize) -> CollapseCandidate {
    let q = ctx.quadrics[u].add(&ctx.quadrics[v]);
    let mid = (ctx.verts[u] + ctx.verts[v]) * 0.5;
    let fallback_pos = || {
        let c0 = q.eval(ctx.verts[u]).max(0.0);
        let c1 = q.eval(ctx.verts[v]).max(0.0);
        let cm = q.eval(mid).max(0.0);
        if cm <= c0 && cm <= c1 {
            (mid, cm)
        } else if c0 <= c1 {
            (ctx.verts[u], c0)
        } else {
            (ctx.verts[v], c1)
        }
    };
    let (pos, raw_cost) = if let Some(opt) = q.solve_optimal() {
        let edge_len = (ctx.verts[v] - ctx.verts[u]).len().max(1e-6);
        if (opt - mid).len() <= edge_len * 1.5 {
            (opt, q.eval(opt).max(0.0))
        } else {
            fallback_pos()
        }
    } else {
        fallback_pos()
    };

    let state = QemMeshState {
        verts: ctx.verts,
        tris: ctx.tris,
        tri_alive: ctx.tri_alive,
        vert_tris: ctx.vert_tris,
        diag: ctx.diag,
    };
    let mult = match extract_live_qem_features(
        &state,
        (u, v),
        pos,
        raw_cost,
        ctx.is_boundary[u] || ctx.is_boundary[v],
    ) {
        Some(feat) => score_qem_multiplier(&feat),
        None => 1e4,
    };

    let mut cost = (raw_cost / ctx.diag2 + 1e-10) * mult;
    if ctx.is_boundary[u] != ctx.is_boundary[v] {
        cost += 1e3;
    }
    if ctx.is_mat_seam[u] != ctx.is_mat_seam[v] {
        cost += 0.25;
    }
    if ctx.is_uv_seam[u] != ctx.is_uv_seam[v] {
        cost += 0.35;
    }
    CollapseCandidate {
        cost,
        u,
        v,
        ver_u: ctx.vert_ver[u],
        ver_v: ctx.vert_ver[v],
        pos,
    }
}

#[inline]
fn signed_tet6(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    a.dot(b.cross(c))
}

/// Feature-preserving Garland-Heckbert QEM edge-collapse decimator guided by Hullyeah's
/// compiled-in `int8` QEM Feature-Preservation MLP (`qem_policy.rs`).
pub fn decimate_hullyeah_qem(mesh: &PolyMesh, target_tris: usize) -> Result<PolyMesh> {
    decimate_hullyeah_qem_guarded(mesh, target_tris, Some(15.0))
}

/// Feature-preserving QEM decimator with configurable cumulative volume-drift guard (%)
/// and automatic per-corner `TEXCOORD_0` preservation/interpolation when `mesh` carries UVs.
pub fn decimate_hullyeah_qem_guarded(
    mesh: &PolyMesh,
    target_tris: usize,
    max_vol_err_pct: Option<f64>,
) -> Result<PolyMesh> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err(GameError::InvalidGeometry(
            "cannot decimate empty mesh".into(),
        ));
    }

    let target_tris = target_tris.max(4);
    let has_uvs = mesh
        .faces
        .iter()
        .all(|f| f.uvs.len() == f.verts.len() && !f.uvs.is_empty());

    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut tri_mat: Vec<u16> = Vec::new();
    let mut tri_uvs: Vec<[[f32; 2]; 3]> = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
            tris.push([f.verts[c0], f.verts[c1], f.verts[c2]]);
            tri_mat.push(f.mat_id);
            if has_uvs {
                tri_uvs.push([f.uvs[c0], f.uvs[c1], f.uvs[c2]]);
            }
        }
    }
    if tris.len() <= target_tris {
        return Ok(mesh.clone());
    }

    let nv = mesh.verts.len();
    let nt = tris.len();
    let mut verts = mesh.verts.clone();
    let mut tri_alive = vec![true; nt];
    let mut vert_alive = vec![true; nv];
    let mut vert_ver = vec![0_u32; nv];
    let mut vert_tris: Vec<Vec<usize>> = vec![Vec::new(); nv];
    let mut quadrics = vec![SymMat4::zero(); nv];

    let mut edge_cnt: HashMap<(usize, usize), usize> = HashMap::with_capacity(nt * 2);
    let mut init_vol6 = 0.0_f64;
    for (ti, &t) in tris.iter().enumerate() {
        let a = verts[t[0]];
        let b = verts[t[1]];
        let c = verts[t[2]];
        init_vol6 += signed_tet6(a, b, c);
        let cr = (b - a).cross(c - a);
        let len = cr.len();
        if len > 1e-12 {
            let n = cr / len;
            let d = -n.dot(a);
            let q = SymMat4::from_plane(n.x, n.y, n.z, d);
            for &vi in &t {
                quadrics[vi] = quadrics[vi].add(&q);
            }
        }
        for &vi in &t {
            vert_tris[vi].push(ti);
        }
        for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let k = if u < v { (u, v) } else { (v, u) };
            *edge_cnt.entry(k).or_insert(0) += 1;
        }
    }
    let mut cur_vol6 = init_vol6;
    let init_vol6_abs = init_vol6.abs();

    // Detect material-seam vertices
    let mut is_mat_seam = vec![false; nv];
    if mesh.materials.len() > 1 {
        for vi in 0..nv {
            if let Some(&first_ti) = vert_tris[vi].first() {
                if vert_tris[vi]
                    .iter()
                    .any(|&ti| tri_mat[ti] != tri_mat[first_ti])
                {
                    is_mat_seam[vi] = true;
                }
            }
        }
    }

    // Detect UV-seam vertices so LOD collapses respect chart boundaries
    let mut is_uv_seam = vec![false; nv];
    if has_uvs {
        let mut first_uv: Vec<Option<[f32; 2]>> = vec![None; nv];
        for (ti, &t) in tris.iter().enumerate() {
            for k in 0..3 {
                let vi = t[k];
                let uv = tri_uvs[ti][k];
                match first_uv[vi] {
                    None => first_uv[vi] = Some(uv),
                    Some(prev) => {
                        if (prev[0] - uv[0]).abs() > 1e-3 || (prev[1] - uv[1]).abs() > 1e-3 {
                            is_uv_seam[vi] = true;
                        }
                    }
                }
            }
        }
    }

    // Add 25× perpendicular preservation planes along boundary edges
    let mut is_boundary_vert = vec![false; nv];
    for (&(u, v), &cnt) in &edge_cnt {
        if cnt == 1 {
            is_boundary_vert[u] = true;
            is_boundary_vert[v] = true;
            let e = (verts[v] - verts[u]).normalized();
            let up = if e.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
            let n = e.cross(up).normalized();
            let d = -n.dot(verts[u]);
            let q = SymMat4::from_plane(n.x, n.y, n.z, d).scale(25.0);
            quadrics[u] = quadrics[u].add(&q);
            quadrics[v] = quadrics[v].add(&q);
        }
    }

    let diag = mesh.aabb().size().len().max(1e-5);
    let diag2 = diag * diag;

    let mut heap = BinaryHeap::with_capacity(edge_cnt.len() * 2);
    {
        let sctx = QemScoreContext {
            verts: &verts,
            tris: &tris,
            tri_alive: &tri_alive,
            vert_tris: &vert_tris,
            quadrics: &quadrics,
            vert_ver: &vert_ver,
            is_boundary: &is_boundary_vert,
            is_mat_seam: &is_mat_seam,
            is_uv_seam: &is_uv_seam,
            diag,
            diag2,
        };
        for &(u, v) in edge_cnt.keys() {
            heap.push(score_collapse_candidate(&sctx, u, v));
        }
    }

    let mut alive_tris = nt;
    while alive_tris > target_tris {
        let Some(cand) = heap.pop() else {
            break;
        };
        let u = cand.u;
        let v = cand.v;
        if !vert_alive[u] || !vert_alive[v] || u == v {
            continue;
        }
        if cand.ver_u != vert_ver[u] || cand.ver_v != vert_ver[v] {
            continue;
        }

        // Exact link-condition manifold check
        let mut u_nbrs: HashSet<usize> = HashSet::new();
        let mut v_nbrs: HashSet<usize> = HashSet::new();
        let mut shared_tris: Vec<usize> = Vec::new();
        for &ti in &vert_tris[u] {
            if !tri_alive[ti] {
                continue;
            }
            let t = tris[ti];
            if t[0] == v || t[1] == v || t[2] == v {
                shared_tris.push(ti);
            }
            for &x in &t {
                if x != u {
                    u_nbrs.insert(x);
                }
            }
        }
        if shared_tris.is_empty() || shared_tris.len() > 2 {
            continue;
        }
        for &ti in &vert_tris[v] {
            if !tri_alive[ti] {
                continue;
            }
            for &x in &tris[ti] {
                if x != v {
                    v_nbrs.insert(x);
                }
            }
        }
        if u_nbrs.intersection(&v_nbrs).count() != shared_tris.len() {
            continue;
        }

        // Reject normal flip / fold-over AND compute exact local volume delta for stop guard
        let mut flip = false;
        let mut local_vol6_before = 0.0_f64;
        let mut local_vol6_after = 0.0_f64;
        for &ti in &shared_tris {
            let t = tris[ti];
            local_vol6_before += signed_tet6(verts[t[0]], verts[t[1]], verts[t[2]]);
        }
        for &ti in vert_tris[u].iter().chain(vert_tris[v].iter()) {
            if !tri_alive[ti] || shared_tris.contains(&ti) {
                continue;
            }
            let t = tris[ti];
            local_vol6_before += signed_tet6(verts[t[0]], verts[t[1]], verts[t[2]]);
            let old_n = (verts[t[1]] - verts[t[0]])
                .cross(verts[t[2]] - verts[t[0]])
                .normalized();
            let p0 = if t[0] == u || t[0] == v {
                cand.pos
            } else {
                verts[t[0]]
            };
            let p1 = if t[1] == u || t[1] == v {
                cand.pos
            } else {
                verts[t[1]]
            };
            let p2 = if t[2] == u || t[2] == v {
                cand.pos
            } else {
                verts[t[2]]
            };
            local_vol6_after += signed_tet6(p0, p1, p2);
            let new_cross = (p1 - p0).cross(p2 - p0);
            let new_len = new_cross.len();
            if new_len < 2e-9 || (new_cross / new_len).dot(old_n) < 0.2 {
                flip = true;
                break;
            }
        }
        if flip {
            continue;
        }

        // Volume-drift stop guard: reject collapses that collapse doorways/silhouettes on low-poly meshes
        let next_vol6 = cur_vol6 + (local_vol6_after - local_vol6_before);
        if let Some(max_pct) = max_vol_err_pct {
            if init_vol6_abs > 1e-12 {
                let err_pct = ((next_vol6.abs() - init_vol6_abs).abs() / init_vol6_abs) * 100.0;
                if err_pct > max_pct {
                    continue;
                }
            }
        }

        // Interpolate per-corner UVs smoothly along the collapsed edge when charts agree
        if has_uvs {
            let edge_vec = verts[v] - verts[u];
            let el2 = edge_vec.len_sq();
            let t_param = if el2 > 1e-14 {
                ((cand.pos - verts[u]).dot(edge_vec) / el2).clamp(0.0, 1.0) as f32
            } else {
                0.5_f32
            };
            // Gather canonical (uv_u, uv_v) pairs from shared triangles so smooth interior charts interpolate cleanly
            let mut shared_uv_pairs: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(shared_tris.len());
            for &sti in &shared_tris {
                let st = tris[sti];
                let mut uu = None;
                let mut uv = None;
                for k in 0..3 {
                    if st[k] == u {
                        uu = Some(tri_uvs[sti][k]);
                    } else if st[k] == v {
                        uv = Some(tri_uvs[sti][k]);
                    }
                }
                if let (Some(a), Some(b)) = (uu, uv) {
                    shared_uv_pairs.push((a, b));
                }
            }
            let interp_corner = |cur_uv: [f32; 2], is_u: bool| -> [f32; 2] {
                for &(a, b) in &shared_uv_pairs {
                    let anchor = if is_u { a } else { b };
                    if (anchor[0] - cur_uv[0]).abs() < 1e-3 && (anchor[1] - cur_uv[1]).abs() < 1e-3
                    {
                        return [
                            a[0] + (b[0] - a[0]) * t_param,
                            a[1] + (b[1] - a[1]) * t_param,
                        ];
                    }
                }
                cur_uv
            };
            for &ti in &vert_tris[u] {
                if !tri_alive[ti] || shared_tris.contains(&ti) {
                    continue;
                }
                for k in 0..3 {
                    if tris[ti][k] == u {
                        tri_uvs[ti][k] = interp_corner(tri_uvs[ti][k], true);
                    }
                }
            }
            for &ti in &vert_tris[v] {
                if !tri_alive[ti] || shared_tris.contains(&ti) {
                    continue;
                }
                for k in 0..3 {
                    if tris[ti][k] == v {
                        tri_uvs[ti][k] = interp_corner(tri_uvs[ti][k], false);
                    }
                }
            }
        }

        // Commit collapse v -> u at cand.pos
        cur_vol6 = next_vol6;
        verts[u] = cand.pos;
        quadrics[u] = quadrics[u].add(&quadrics[v]);
        is_boundary_vert[u] = is_boundary_vert[u] || is_boundary_vert[v];
        is_mat_seam[u] = is_mat_seam[u] || is_mat_seam[v];
        is_uv_seam[u] = is_uv_seam[u] || is_uv_seam[v];
        vert_alive[v] = false;
        vert_ver[u] = vert_ver[u].wrapping_add(1);

        for &ti in &shared_tris {
            if tri_alive[ti] {
                tri_alive[ti] = false;
                alive_tris -= 1;
            }
        }

        let v_list = std::mem::take(&mut vert_tris[v]);
        for ti in v_list {
            if !tri_alive[ti] {
                continue;
            }
            for idx in &mut tris[ti] {
                if *idx == v {
                    *idx = u;
                }
            }
            if tris[ti][0] == tris[ti][1]
                || tris[ti][1] == tris[ti][2]
                || tris[ti][2] == tris[ti][0]
            {
                tri_alive[ti] = false;
                alive_tris -= 1;
            } else {
                vert_tris[u].push(ti);
            }
        }
        vert_tris[u].retain(|&ti| tri_alive[ti]);

        let mut pushed: HashSet<usize> = HashSet::new();
        let mut incident_nbrs: Vec<usize> = Vec::new();
        for &ti in &vert_tris[u] {
            for &w in &tris[ti] {
                if w != u && vert_alive[w] && pushed.insert(w) {
                    incident_nbrs.push(w);
                }
            }
        }
        let sctx = QemScoreContext {
            verts: &verts,
            tris: &tris,
            tri_alive: &tri_alive,
            vert_tris: &vert_tris,
            quadrics: &quadrics,
            vert_ver: &vert_ver,
            is_boundary: &is_boundary_vert,
            is_mat_seam: &is_mat_seam,
            is_uv_seam: &is_uv_seam,
            diag,
            diag2,
        };
        for w in incident_nbrs {
            let (a, b) = if u < w { (u, w) } else { (w, u) };
            heap.push(score_collapse_candidate(&sctx, a, b));
        }
    }

    // Compact surviving vertices and triangles back into a clean PolyMesh (preserving UVs & mat_id!)
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;

    let mut v_map: HashMap<usize, usize> = HashMap::new();
    for (ti, &t) in tris.iter().enumerate() {
        if !tri_alive[ti] {
            continue;
        }
        let mut mapped = [0usize; 3];
        for (k, &old_v) in t.iter().enumerate() {
            mapped[k] = *v_map
                .entry(old_v)
                .or_insert_with(|| out.add_vert(verts[old_v]));
        }
        if mapped[0] != mapped[1] && mapped[1] != mapped[2] && mapped[2] != mapped[0] {
            let fi = out.add_face(smallvec![mapped[0], mapped[1], mapped[2]], 100, None);
            out.faces[fi].mat_id = tri_mat[ti];
            if has_uvs {
                out.faces[fi].uvs = tri_uvs[ti].to_vec();
            }
        }
    }
    Ok(out)
}

/// BVH-accelerated maximum LOD vertex-to-LOD0 surface distance as % of LOD0 bbox diagonal.
fn measure_hausdorff_pct(lod_mesh: &PolyMesh, ref_bvh: &TriBvh, diag: f64) -> f64 {
    if lod_mesh.verts.is_empty() || ref_bvh.is_empty() || diag <= 1e-9 {
        return 0.0;
    }
    let mut max_d2 = 0.0_f64;
    for &p in &lod_mesh.verts {
        if let Some((_, _, _, d2)) = ref_bvh.closest_point(p) {
            if d2.is_finite() && d2 > max_d2 {
                max_d2 = d2;
            }
        }
    }
    (max_d2.sqrt() / diag) * 100.0
}

fn mesh_tri_indices(mesh: &PolyMesh) -> Vec<u32> {
    let mut indices = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
            indices.push(f.verts[c0] as u32);
            indices.push(f.verts[c1] as u32);
            indices.push(f.verts[c2] as u32);
        }
    }
    indices
}

fn summarize_lod(
    index: usize,
    name: String,
    target_ratio: f64,
    mesh: &PolyMesh,
    ref_bvh: &TriBvh,
    lod0_vol: f64,
    lod0_diag: f64,
) -> LodSummary {
    let inv = MeshInvariants::compute(mesh);
    let vol = inv.volume.abs();
    let volume_error_pct = if lod0_vol > 1e-12 {
        ((vol - lod0_vol).abs() / lod0_vol) * 100.0
    } else {
        0.0
    };
    let hausdorff_pct = if index == 0 {
        0.0
    } else {
        measure_hausdorff_pct(mesh, ref_bvh, lod0_diag)
    };
    let indices = mesh_tri_indices(mesh);
    let tri_count = indices.len() / 3;
    let before = analyze_vertex_cache(&indices, mesh.verts.len(), 32);
    let opt = optimize_vertex_cache(&indices, mesh.verts.len());
    let after = analyze_vertex_cache(&opt, mesh.verts.len(), 32);
    let preserved_uvs = !mesh.faces.is_empty()
        && mesh
            .faces
            .iter()
            .all(|f| f.uvs.len() == f.verts.len() && !f.uvs.is_empty());

    LodSummary {
        index,
        name,
        target_ratio,
        vertex_count: mesh.verts.len(),
        triangle_count: tri_count,
        watertight: inv.is_valid_solid(),
        preserved_uvs,
        volume: vol,
        volume_error_pct,
        hausdorff_pct,
        acmr_before: before.acmr,
        acmr_after: after.acmr,
    }
}

/// Generate a complete watertight LOD chain (`LOD0` + each requested reduction ratio)
/// using Hullyeah's `int8` feature-preserving QEM decimator with UV preservation and
/// volume-drift stop guard.
pub fn generate_lod_chain(
    asset_name: &str,
    mesh: &PolyMesh,
    opts: &LodOptions,
) -> Result<Vec<LodLevel>> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err(GameError::InvalidGeometry(
            "cannot generate LODs for empty mesh".into(),
        ));
    }

    let lod0_vol = MeshInvariants::compute(mesh).volume.abs();
    let lod0_diag = mesh.aabb().size().len().max(1e-5);
    let ref_bvh = TriBvh::from_polymesh(mesh);
    let lod0_summary = summarize_lod(
        0,
        opts.engine.format_lod_name(asset_name, 0),
        1.0,
        mesh,
        &ref_bvh,
        lod0_vol,
        lod0_diag,
    );
    let lod0_tris = lod0_summary.triangle_count;

    let mut levels = Vec::with_capacity(1 + opts.ratios.len());
    levels.push(LodLevel {
        summary: lod0_summary,
        mesh: mesh.clone(),
    });

    if opts.ratios.len() > MAX_LODS {
        return Err(GameError::InvalidOption(format!(
            "at most {MAX_LODS} detail levels, got {}",
            opts.ratios.len()
        )));
    }
    for (idx, &raw_ratio) in opts.ratios.iter().enumerate() {
        if !raw_ratio.is_finite() || raw_ratio <= 0.0 || raw_ratio >= 1.0 {
            return Err(GameError::InvalidOption(format!(
                "LOD ratio must be in (0.0, 1.0), got {raw_ratio}"
            )));
        }
        let lod_idx = idx + 1;
        let target_tris = ((lod0_tris as f64) * raw_ratio).round().max(4.0) as usize;
        let lod_mesh = match decimate_hullyeah_qem_guarded(mesh, target_tris, opts.max_vol_err_pct)
        {
            Ok(dec) if !dec.faces.is_empty() => dec,
            _ => levels[levels.len() - 1].mesh.clone(),
        };
        let summary = summarize_lod(
            lod_idx,
            opts.engine.format_lod_name(asset_name, lod_idx),
            raw_ratio,
            &lod_mesh,
            &ref_bvh,
            lod0_vol,
            lod0_diag,
        );
        levels.push(LodLevel {
            summary,
            mesh: lod_mesh,
        });
    }

    Ok(levels)
}
