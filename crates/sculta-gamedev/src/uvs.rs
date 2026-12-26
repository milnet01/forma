//! Game-ready UV0, Lightmap UV1, texel density analysis, and MikkTSpace-compatible tangents.
//!
//! Combines two complementary UV engines:
//! 1. **World-Scale Box UV0** (`project_box_uv0`): Z-up-aligned uniform texel density
//!    (`1 UV = scale_per_uv` m) for tiling modular architecture and trim sheets (Sculta #67).
//! 2. **Hullyeah Adaptive UV Unwrapper & MaxRects Atlas Packer** (`unwrap_hullyeah_atlas`,
//!    ported from `wrong-nebula/hullyeah`):
//!    - Compiled-in `int8` Per-Mesh UV Strategy Controller (`1,468 B`, Top-2 selection) +
//!      Per-Edge UV Seam Scorer (`748 B`, 88.4% seam accuracy).
//!    - Material-aware area-sorted flood-fill + fold-free small-island absorption.
//!    - Fold-safe local-global 2D ARAP isometric relaxation for curved charts.
//!    - Exact 2D convex-hull minimum-area OBB + recursive low-fill hollow/L-shape chart splitting.
//!    - MaxRects bin packing (`BSSF`, `BAF`, `BLSF`, `ContactBl`) × 4 sort orders × 90° rotation
//!      with mipmap-safe gutter margins — used for Lightmap UV1 (`TEXCOORD_1`) and optional
//!      unique-texture Atlas UV0 (`--uv0-mode atlas`).
//! 3. **MikkTSpace-compatible Tangents** (`compute_triangle_tangents`): orthogonalized `VEC4`
//!    tangents computed on seam-split shading vertices *before* vertex-cache reordering
//!    (Hullyeah PR #8 + `zeux/meshoptimizer#527`).

use crate::uv_policy::{
    extract_edge_seam_features, extract_mesh_uv_features, score_edge_seam, score_uv_configs,
    PackRule, TriUvContext, UvConfig, UV_CONFIGS,
};
use crate::{GameError, Result};
use sculta_core::math::Vec3;
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Uv0Mode {
    /// Uniform world-scale Z-up box projection (ideal for tiling PBR / modular kits).
    #[default]
    Box,
    /// Hullyeah adaptive non-overlapping `[0,1]^2` ARAP + OBB + MaxRects atlas (ideal for baked PBR/ORM).
    Atlas,
    /// 1-draw-call `64×64` color-palette swatch atlas (Synty / KayKit / LowPolyCrate stylized workflow).
    Palette,
    /// CAD face-tag horizontal trim-sheet UV snapper (Insomniac "Ultimate Trim" hard-surface workflow).
    TrimSheet,
}

impl FromStr for Uv0Mode {
    type Err = GameError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "box" | "world" | "triplanar" => Ok(Self::Box),
            "atlas" | "hullyeah" | "unwrap" | "packed" => Ok(Self::Atlas),
            "palette" | "swatch" | "color_palette" => Ok(Self::Palette),
            "trim" | "trimsheet" | "trim_sheet" | "ultimate_trim" => Ok(Self::TrimSheet),
            other => Err(GameError::InvalidOption(format!(
                "unknown uv0 mode '{other}' (expected: box, atlas, palette, trim_sheet)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Vec2 {
    x: f64,
    y: f64,
}

impl Vec2 {
    const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Uniform world-scale box projection (`1 UV unit = scale_per_uv` model units) for every face corner.
///
/// Projection planes keep Z-up upright on all vertical walls (`+X`, `-X`, `+Y`, `-Y`) so bricks,
/// wood grain, and paneling never rotate sideways across corners, and project `+Z`/`-Z` onto `XY`.
#[must_use]
pub fn project_box_uv0(mesh: &PolyMesh, scale_per_uv: f64) -> Vec<Vec<[f32; 2]>> {
    let inv = if scale_per_uv.is_finite() && scale_per_uv > 1e-9 {
        1.0 / scale_per_uv
    } else {
        1.0
    };

    mesh.faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            let n = mesh.face_normal(fi);
            let ax = n.x.abs();
            let ay = n.y.abs();
            let az = n.z.abs();
            f.verts
                .iter()
                .map(|&vi| {
                    let p = mesh.verts.get(vi).copied().unwrap_or(Vec3::ZERO);
                    let (u, v) = if az >= ax && az >= ay {
                        if n.z >= 0.0 {
                            (p.x * inv, p.y * inv)
                        } else {
                            (p.x * inv, -p.y * inv)
                        }
                    } else if ax >= ay {
                        if n.x >= 0.0 {
                            (p.y * inv, p.z * inv)
                        } else {
                            (-p.y * inv, p.z * inv)
                        }
                    } else if n.y >= 0.0 {
                        (-p.x * inv, p.z * inv)
                    } else {
                        (p.x * inv, p.z * inv)
                    };
                    [u as f32, v as f32]
                })
                .collect()
        })
        .collect()
}

/// Apply world-scale box UV0 directly onto a `PolyMesh`'s per-face UV arrays.
pub fn apply_box_uv0(mesh: &mut PolyMesh, scale_per_uv: f64) {
    let uvs = project_box_uv0(mesh, scale_per_uv);
    for (face, face_uvs) in mesh.faces.iter_mut().zip(uvs) {
        face.uvs = face_uvs;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TexelDensityReport {
    pub texture_res: u32,
    pub sample_triangles: usize,
    pub min_px_per_m: f64,
    pub median_px_per_m: f64,
    pub max_px_per_m: f64,
    /// `max / min` ratio (1.0 = perfectly uniform texel density).
    pub variance_ratio: f64,
    pub degenerate_uv_tris: usize,
}

/// Measure texel density (`sqrt(uv_area / world_area) * texture_res`) across all triangles.
#[must_use]
pub fn measure_texel_density(
    mesh: &PolyMesh,
    face_uvs: &[Vec<[f32; 2]>],
    texture_res: u32,
) -> TexelDensityReport {
    let res = f64::from(texture_res.max(1));
    let mut densities: Vec<f64> = Vec::new();
    let mut degenerate_uv_tris = 0usize;

    for (fi, f) in mesh.faces.iter().enumerate() {
        let Some(uvs) = face_uvs.get(fi) else {
            continue;
        };
        if uvs.len() != f.verts.len() {
            continue;
        }
        for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
            let p0 = mesh.verts[f.verts[c0]];
            let p1 = mesh.verts[f.verts[c1]];
            let p2 = mesh.verts[f.verts[c2]];
            let world_area = 0.5 * (p1 - p0).cross(p2 - p0).len();
            if world_area <= 1e-12 {
                continue;
            }
            let u0 = uvs[c0];
            let u1 = uvs[c1];
            let u2 = uvs[c2];
            let du1 = f64::from(u1[0] - u0[0]);
            let dv1 = f64::from(u1[1] - u0[1]);
            let du2 = f64::from(u2[0] - u0[0]);
            let dv2 = f64::from(u2[1] - u0[1]);
            let uv_area = 0.5 * (du1 * dv2 - dv1 * du2).abs();
            if uv_area <= 1e-12 {
                degenerate_uv_tris += 1;
                continue;
            }
            let px_per_m = (uv_area / world_area).sqrt() * res;
            if px_per_m.is_finite() && px_per_m > 0.0 {
                densities.push(px_per_m);
            }
        }
    }

    if densities.is_empty() {
        return TexelDensityReport {
            texture_res,
            sample_triangles: 0,
            min_px_per_m: 0.0,
            median_px_per_m: 0.0,
            max_px_per_m: 0.0,
            variance_ratio: 0.0,
            degenerate_uv_tris,
        };
    }

    densities.sort_by(f64::total_cmp);
    let min_px_per_m = densities[0];
    let max_px_per_m = densities[densities.len() - 1];
    let median_px_per_m = densities[densities.len() / 2];
    let variance_ratio = if min_px_per_m > 1e-9 {
        max_px_per_m / min_px_per_m
    } else {
        f64::INFINITY
    };

    TexelDensityReport {
        texture_res,
        sample_triangles: densities.len(),
        min_px_per_m,
        median_px_per_m,
        max_px_per_m,
        variance_ratio,
        degenerate_uv_tris,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightmapUv1Report {
    pub map_res: u32,
    pub gutter_px: f64,
    pub chart_count: usize,
    /// True UV area coverage in `[0.0, 1.0]` (sum of UV triangle areas inside `[0,1]^2`).
    pub utilization: f64,
    /// Area-weighted texel density coefficient of variation (`0.0` = perfectly uniform).
    pub texel_cv: f64,
    /// Winning `int8` policy config index in `0..12` selected by Hullyeah's controller.
    pub selected_config: usize,
    pub in_unit_bounds: bool,
    pub overlapping_charts: usize,
}

struct TriChart {
    tris: Vec<usize>,
    local_uvs: Vec<[Vec2; 3]>,
    w: f64,
    h: f64,
    uv_area: f64,
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Debug, Clone, Copy)]
struct Placement {
    x: f64,
    y: f64,
    rotated: bool,
}

struct FlattenedTris {
    tris: Vec<[usize; 3]>,
    tri_face: Vec<usize>,
    tri_corners: Vec<[usize; 3]>,
    tri_mat: Vec<u16>,
    normals: Vec<Vec3>,
    areas: Vec<f64>,
    edge_tris: HashMap<(usize, usize), Vec<usize>>,
}

fn flatten_polymesh_tris(mesh: &PolyMesh) -> FlattenedTris {
    let mut tris = Vec::new();
    let mut tri_face = Vec::new();
    let mut tri_corners = Vec::new();
    let mut tri_mat = Vec::new();
    let mut normals = Vec::new();
    let mut areas = Vec::new();

    for (fi, f) in mesh.faces.iter().enumerate() {
        for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
            let v0 = f.verts[c0];
            let v1 = f.verts[c1];
            let v2 = f.verts[c2];
            let p0 = mesh.verts[v0];
            let p1 = mesh.verts[v1];
            let p2 = mesh.verts[v2];
            let cr = (p1 - p0).cross(p2 - p0);
            let len = cr.len();
            let n = if len > 1e-14 { cr / len } else { Vec3::Z };
            let area = (0.5 * len).max(1e-9);
            tris.push([v0, v1, v2]);
            tri_face.push(fi);
            tri_corners.push([c0, c1, c2]);
            tri_mat.push(f.mat_id);
            normals.push(n);
            areas.push(area);
        }
    }

    let mut edge_tris: HashMap<(usize, usize), Vec<usize>> =
        HashMap::with_capacity(tris.len() * 2);
    for (ti, &t) in tris.iter().enumerate() {
        for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let key = if u < v { (u, v) } else { (v, u) };
            edge_tris.entry(key).or_default().push(ti);
        }
    }

    FlattenedTris {
        tris,
        tri_face,
        tri_corners,
        tri_mat,
        normals,
        areas,
        edge_tris,
    }
}

/// Hullyeah adaptive UV unwrapper & MaxRects atlas packer.
///
/// Runs the compiled-in `int8` Per-Mesh UV Strategy Controller to select the Top-2 configs out
/// of 12, segments material-respecting charts (with optional `int8` per-edge seam blending and
/// fold-free small-island absorption), applies fold-safe local-global 2D ARAP relaxation on curved
/// charts, aligns every chart to its exact 2D convex-hull OBB, recursively splits hollow/L-shape
/// charts, and packs with MaxRects (`BSSF`/`BAF`/`BLSF`/`ContactBl`) × 4 sort orders × 90° rotation.
#[must_use]
pub fn unwrap_hullyeah_atlas(
    mesh: &PolyMesh,
    max_angle_deg: f64,
    map_res: u32,
    gutter_px: f64,
) -> (Vec<Vec<[f32; 2]>>, LightmapUv1Report) {
    let res = map_res.max(32);
    let gutter_px = gutter_px.clamp(1.0, (f64::from(res) * 0.08).max(1.0));
    let margin = (gutter_px / f64::from(res)).clamp(0.002, 0.05);

    let flat = flatten_polymesh_tris(mesh);
    if flat.tris.is_empty() {
        return (
            vec![Vec::new(); mesh.faces.len()],
            LightmapUv1Report {
                map_res: res,
                gutter_px,
                chart_count: 0,
                utilization: 0.0,
                texel_cv: 0.0,
                selected_config: 0,
                in_unit_bounds: true,
                overlapping_charts: 0,
            },
        );
    }

    let bb = mesh.aabb();
    let ctx = TriUvContext {
        verts: &mesh.verts,
        tris: &flat.tris,
        normals: &flat.normals,
        areas: &flat.areas,
        edge_tris: &flat.edge_tris,
        bb_min: bb.min,
        bb_size: bb.size(),
    };

    let m_feat = extract_mesh_uv_features(&ctx, max_angle_deg, margin);
    let scores = score_uv_configs(&m_feat);
    let mut order: Vec<usize> = (0..UV_CONFIGS.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));

    let mut best_obj = f64::NEG_INFINITY;
    let mut best_tri_uvs: Vec<[Vec2; 3]> = Vec::new();
    let mut best_report = LightmapUv1Report {
        map_res: res,
        gutter_px,
        chart_count: 0,
        utilization: 0.0,
        texel_cv: 0.0,
        selected_config: 0,
        in_unit_bounds: true,
        overlapping_charts: 0,
    };

    // Evaluate only the Top-2 `int8` policy-ranked configs (6x faster than 12-config sweep!)
    for &ci in order.iter().take(2) {
        let (tri_uvs, rep) =
            unwrap_with_config(mesh, &flat, &ctx, max_angle_deg, margin, res, gutter_px, ci);
        let obj = rep.utilization - 0.08 * rep.texel_cv;
        if obj > best_obj {
            best_obj = obj;
            best_tri_uvs = tri_uvs;
            best_report = rep;
        }
    }

    // Scatter per-triangle UVs cleanly back to per-face-corner arrays
    let mut out_faces: Vec<Vec<[f32; 2]>> = mesh
        .faces
        .iter()
        .map(|f| vec![[0.0_f32, 0.0_f32]; f.verts.len()])
        .collect();
    let mut in_unit_bounds = true;
    for (ti, uvs) in best_tri_uvs.iter().enumerate() {
        let fi = flat.tri_face[ti];
        let corners = flat.tri_corners[ti];
        for (k, &ci) in corners.iter().enumerate() {
            let u = uvs[k].x;
            let v = uvs[k].y;
            if !(-1e-5..=1.0 + 1e-5).contains(&u) || !(-1e-5..=1.0 + 1e-5).contains(&v) {
                in_unit_bounds = false;
            }
            out_faces[fi][ci] = [u.clamp(0.0, 1.0) as f32, v.clamp(0.0, 1.0) as f32];
        }
    }
    best_report.in_unit_bounds = in_unit_bounds;

    (out_faces, best_report)
}

/// Generate a strictly non-overlapping `[0, 1]^2` lightmap UV1 atlas using Hullyeah's adaptive
/// `int8`-policy ARAP + OBB + MaxRects unwrapper with mipmap-safe gutter padding.
#[must_use]
pub fn generate_lightmap_uv1(
    mesh: &PolyMesh,
    map_res: u32,
    gutter_px: f64,
) -> (Vec<Vec<[f32; 2]>>, LightmapUv1Report) {
    unwrap_hullyeah_atlas(mesh, 45.0, map_res, gutter_px)
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal Hullyeah UV solver taking precomputed mesh/triangle context"
)]
fn unwrap_with_config(
    mesh: &PolyMesh,
    flat: &FlattenedTris,
    ctx: &TriUvContext<'_>,
    max_angle_deg: f64,
    margin: f64,
    map_res: u32,
    gutter_px: f64,
    cfg_idx: usize,
) -> (Vec<[Vec2; 3]>, LightmapUv1Report) {
    let cfg: UvConfig = UV_CONFIGS[cfg_idx];
    let n = flat.tris.len();
    let eff_angle = (max_angle_deg * cfg.angle_scale).clamp(12.0, 86.0);
    let cos_thresh = eff_angle.to_radians().cos();
    let total_area: f64 = flat.areas.iter().sum();

    // Build material-aware triangle adjacency (optionally carrying `int8` per-edge seam probability)
    let mut adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    if cfg.seam_blend > 0.0 {
        let mut v_deg = vec![0usize; mesh.verts.len()];
        let mut edge_len_sum = 0.0;
        let mut edge_len_cnt = 0usize;
        for &(u, v) in flat.edge_tris.keys() {
            v_deg[u] += 1;
            v_deg[v] += 1;
            edge_len_sum += (mesh.verts[v] - mesh.verts[u]).len();
            edge_len_cnt += 1;
        }
        let mean_e = edge_len_sum / edge_len_cnt.max(1) as f64;
        for (&(u, v), ts) in &flat.edge_tris {
            if ts.len() == 2 {
                if flat.tri_mat[ts[0]] != flat.tri_mat[ts[1]] {
                    continue;
                }
                // Coplanar sub-triangles of the same PolyMesh face never break along internal diagonals
                let sp = if flat.tri_face[ts[0]] == flat.tri_face[ts[1]] {
                    0.0
                } else {
                    let ef = extract_edge_seam_features(ctx, (u, v), (ts[0], ts[1]), &v_deg, mean_e);
                    score_edge_seam(&ef)
                };
                adj[ts[0]].push((ts[1], sp));
                adj[ts[1]].push((ts[0], sp));
            }
        }
    } else {
        for ts in flat.edge_tris.values() {
            if ts.len() == 2 && flat.tri_mat[ts[0]] == flat.tri_mat[ts[1]] {
                adj[ts[0]].push((ts[1], 0.0));
                adj[ts[1]].push((ts[0], 0.0));
            }
        }
    }

    // Seed flood-fill from largest-area triangles first so major surfaces claim coherent charts
    let mut seed_order: Vec<usize> = (0..n).collect();
    seed_order.sort_by(|&a, &b| flat.areas[b].total_cmp(&flat.areas[a]));

    let mut tri_chart = vec![usize::MAX; n];
    let mut chart_tris: Vec<Vec<usize>> = Vec::new();
    let mut chart_avg_n: Vec<Vec3> = Vec::new();
    let mut q = VecDeque::new();

    for seed in seed_order {
        if tri_chart[seed] != usize::MAX {
            continue;
        }
        let cid = chart_tris.len();
        let seed_n = flat.normals[seed];
        let mut c_tris = Vec::new();
        let mut avg_n = Vec3::ZERO;
        tri_chart[seed] = cid;
        q.push_back(seed);
        while let Some(u) = q.pop_front() {
            c_tris.push(u);
            avg_n += flat.normals[u] * flat.areas[u];
            let cur_n = if avg_n.len_sq() > 1e-12 {
                avg_n.normalized()
            } else {
                seed_n
            };
            for &(v, seam_p) in &adj[u] {
                if tri_chart[v] != usize::MAX {
                    continue;
                }
                let same_face = flat.tri_face[u] == flat.tri_face[v];
                let eff_cos = if cfg.seam_blend > 0.0 {
                    (cos_thresh + cfg.seam_blend * (seam_p - 0.5) * 0.45).clamp(0.15, 0.995)
                } else {
                    cos_thresh
                };
                if same_face
                    || (flat.normals[v].dot(cur_n) >= eff_cos
                        && flat.normals[v].dot(seed_n) >= eff_cos * 0.85)
                {
                    tri_chart[v] = cid;
                    q.push_back(v);
                }
            }
        }
        chart_tris.push(c_tris);
        chart_avg_n.push(avg_n);
    }

    // Fold-free small-island absorption (3 passes)
    let min_absorb_area = total_area * cfg.absorb_area_frac;
    for _pass in 0..3 {
        let mut merged_any = false;
        let num_c = chart_tris.len();
        for cid in 0..num_c {
            if chart_tris[cid].is_empty() {
                continue;
            }
            let c_area: f64 = chart_tris[cid].iter().map(|&ti| flat.areas[ti]).sum();
            if chart_tris[cid].len() > 4 && c_area >= min_absorb_area {
                continue;
            }
            let my_n = if chart_avg_n[cid].len_sq() > 1e-12 {
                chart_avg_n[cid].normalized()
            } else {
                Vec3::Z
            };

            let mut best_nbr: Option<(usize, f64)> = None;
            for &ti in &chart_tris[cid] {
                for &(nb_t, _) in &adj[ti] {
                    let nb_c = tri_chart[nb_t];
                    if nb_c == cid || nb_c == usize::MAX || chart_tris[nb_c].is_empty() {
                        continue;
                    }
                    let nb_n = chart_avg_n[nb_c].normalized();
                    let d = my_n.dot(nb_n);
                    if d > 0.30 && best_nbr.is_none_or(|(_, bd)| d > bd) {
                        best_nbr = Some((nb_c, d));
                    }
                }
            }

            if let Some((dst, _)) = best_nbr {
                let cand_avg = (chart_avg_n[dst] + chart_avg_n[cid]).normalized();
                let fold_free = chart_tris[cid]
                    .iter()
                    .all(|&ti| flat.normals[ti].dot(cand_avg) > 0.20)
                    && chart_tris[dst]
                        .iter()
                        .all(|&ti| flat.normals[ti].dot(cand_avg) > 0.20);
                if fold_free {
                    let moved = std::mem::take(&mut chart_tris[cid]);
                    let moved_n = chart_avg_n[cid];
                    for &ti in &moved {
                        tri_chart[ti] = dst;
                    }
                    chart_tris[dst].extend(moved);
                    chart_avg_n[dst] += moved_n;
                    merged_any = true;
                }
            }
        }
        if !merged_any {
            break;
        }
    }

    // Project each chart -> fold-safe 2D ARAP relaxation -> exact 2D convex-hull OBB ->
    // recursive low-fill hollow/L-shape splitting (keeping quad/ngon PolyMesh faces intact!).
    let mut charts: Vec<TriChart> = Vec::new();
    for (cid, c_tris) in chart_tris.into_iter().enumerate() {
        if c_tris.is_empty() {
            continue;
        }
        let avg_n = chart_avg_n[cid];
        let n_dir = if avg_n.len_sq() > 1e-12 {
            avg_n.normalized()
        } else {
            Vec3::Z
        };
        let up = if n_dir.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let t_ax = up.cross(n_dir).normalized();
        let b_ax = n_dir.cross(t_ax).normalized();

        let mut raw_uvs: Vec<[Vec2; 3]> = Vec::with_capacity(c_tris.len());
        let mut needs_relax = false;
        for &ti in &c_tris {
            if flat.normals[ti].dot(n_dir) < 0.96 {
                needs_relax = true;
            }
            let tri = flat.tris[ti];
            let mut uvs = [Vec2::ZERO; 3];
            for (k, slot) in uvs.iter_mut().enumerate() {
                let p = mesh.verts[tri[k]];
                *slot = Vec2::new(p.dot(t_ax), p.dot(b_ax));
            }
            raw_uvs.push(uvs);
        }

        if needs_relax && c_tris.len() >= 2 && c_tris.len() <= 8000 {
            relax_chart_arap(&mesh.verts, &flat.tris, &c_tris, &mut raw_uvs, 8);
        }

        let base_chart = build_obb_chart(c_tris, raw_uvs);
        if cfg.split_fill_thresh > 0.0 && cfg.split_max_depth > 0 {
            split_low_fill_chart(
                base_chart,
                &flat.tri_face,
                cfg.split_fill_thresh,
                cfg.split_max_depth,
                &mut charts,
            );
        } else {
            charts.push(base_chart);
        }
    }

    // 4 deterministic sort orders × MaxRects rule + 14-step binary-search square atlas
    let mut order_area: Vec<usize> = (0..charts.len()).collect();
    order_area.sort_by(|&a, &b| (charts[b].w * charts[b].h).total_cmp(&(charts[a].w * charts[a].h)));

    let mut order_max: Vec<usize> = (0..charts.len()).collect();
    order_max.sort_by(|&a, &b| {
        charts[b]
            .w
            .max(charts[b].h)
            .total_cmp(&charts[a].w.max(charts[a].h))
    });

    let mut order_perim: Vec<usize> = (0..charts.len()).collect();
    order_perim.sort_by(|&a, &b| (charts[b].w + charts[b].h).total_cmp(&(charts[a].w + charts[a].h)));

    let mut order_height: Vec<usize> = (0..charts.len()).collect();
    order_height.sort_by(|&a, &b| charts[b].h.total_cmp(&charts[a].h));

    let total_box_area: f64 = charts.iter().map(|c| c.w * c.h).sum();
    let max_dim = charts
        .iter()
        .map(|c| c.w.max(c.h))
        .fold(1e-5_f64, f64::max);

    let mut best_side = f64::INFINITY;
    let mut best_placements: Vec<Placement> = Vec::new();

    for order in [&order_area, &order_max, &order_perim, &order_height] {
        let mut side = (total_box_area.sqrt() * 1.02)
            .max(max_dim / (1.0 - 2.0 * margin).max(0.5));
        while pack_charts(&charts, order, side, margin, cfg.pack_rule).is_none() {
            side *= 1.18;
        }
        let mut lo = (side / 1.18).max(max_dim);
        let mut hi = side;
        for _ in 0..14 {
            let mid = 0.5 * (lo + hi);
            if pack_charts(&charts, order, mid, margin, cfg.pack_rule).is_some() {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        if hi < best_side {
            if let Some(pl) = pack_charts(&charts, order, hi, margin, cfg.pack_rule) {
                best_side = hi;
                best_placements = pl;
            }
        }
    }

    let inv_side = 1.0 / best_side.max(1e-6);
    let mut out_uvs = vec![[Vec2::ZERO; 3]; n];
    let mut total_uv_area = 0.0;
    let mut density_sum = 0.0;
    let mut density_sq_sum = 0.0;
    let mut weight_sum = 0.0;
    let mut placed_rects: Vec<[f64; 4]> = Vec::with_capacity(charts.len());

    for (ch, pl) in charts.iter().zip(best_placements.iter()) {
        let cw = if pl.rotated { ch.h } else { ch.w };
        let ch_h = if pl.rotated { ch.w } else { ch.h };
        placed_rects.push([
            pl.x * inv_side,
            pl.y * inv_side,
            (pl.x + cw) * inv_side,
            (pl.y + ch_h) * inv_side,
        ]);
        for (&ti, tri_uv) in ch.tris.iter().zip(ch.local_uvs.iter()) {
            let map_pt = |p: Vec2| -> Vec2 {
                let (lx, ly) = if pl.rotated { (p.y, p.x) } else { (p.x, p.y) };
                Vec2::new((pl.x + lx) * inv_side, (pl.y + ly) * inv_side)
            };
            let p0 = map_pt(tri_uv[0]);
            let p1 = map_pt(tri_uv[1]);
            let p2 = map_pt(tri_uv[2]);
            out_uvs[ti] = [p0, p1, p2];
            let uv_area =
                0.5 * ((p1.x - p0.x) * (p2.y - p0.y) - (p1.y - p0.y) * (p2.x - p0.x)).abs();
            total_uv_area += uv_area;
            let w_area = flat.areas[ti];
            if w_area > 1e-10 {
                let rho = (uv_area / w_area).sqrt();
                density_sum += w_area * rho;
                density_sq_sum += w_area * rho * rho;
                weight_sum += w_area;
            }
        }
    }

    let mut overlapping_charts = 0usize;
    let eps = 1e-6;
    for i in 0..placed_rects.len() {
        for j in (i + 1)..placed_rects.len() {
            let a = placed_rects[i];
            let b = placed_rects[j];
            let sep = a[2] <= b[0] + eps
                || b[2] <= a[0] + eps
                || a[3] <= b[1] + eps
                || b[3] <= a[1] + eps;
            if !sep {
                overlapping_charts += 1;
            }
        }
    }

    let texel_cv = if weight_sum > 1e-12 && density_sum > 1e-12 {
        let mean = density_sum / weight_sum;
        let var = (density_sq_sum / weight_sum - mean * mean).max(0.0);
        var.sqrt() / mean
    } else {
        0.0
    };

    let rep = LightmapUv1Report {
        map_res,
        gutter_px,
        chart_count: charts.len(),
        utilization: total_uv_area.clamp(0.0, 1.0),
        texel_cv,
        selected_config: cfg_idx,
        in_unit_bounds: true,
        overlapping_charts,
    };
    (out_uvs, rep)
}

/// Align `raw_uvs` to its exact minimum-area 2D OBB (oriented so `w >= h`) using Andrew's
/// monotone chain convex hull + rotating calipers.
fn build_obb_chart(tris: Vec<usize>, mut raw_uvs: Vec<[Vec2; 3]>) -> TriChart {
    let mut all_pts: Vec<Vec2> = Vec::with_capacity(raw_uvs.len() * 3);
    let mut uv_area = 0.0_f64;
    for uvs in &raw_uvs {
        all_pts.push(uvs[0]);
        all_pts.push(uvs[1]);
        all_pts.push(uvs[2]);
        uv_area += 0.5
            * ((uvs[1].x - uvs[0].x) * (uvs[2].y - uvs[0].y)
                - (uvs[1].y - uvs[0].y) * (uvs[2].x - uvs[0].x))
            .abs();
    }

    let hull = convex_hull_2d(&all_pts);
    let mut best_angle = 0.0_f64;
    let mut best_area = f64::INFINITY;
    let mut best_bounds = (0.0_f64, 0.0_f64, 1e-5_f64, 1e-5_f64);

    let test_angles = if hull.len() >= 2 {
        let mut angs = Vec::with_capacity(hull.len() + 1);
        angs.push(0.0);
        for i in 0..hull.len() {
            let a = hull[i];
            let b = hull[(i + 1) % hull.len()];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            if dx * dx + dy * dy > 1e-12 {
                angs.push(-dy.atan2(dx));
            }
        }
        angs
    } else {
        vec![0.0]
    };

    let sample_pts = if hull.len() >= 3 { &hull } else { &all_pts };
    for ang in test_angles {
        let (s, c) = ang.sin_cos();
        let mut min_u = f64::INFINITY;
        let mut max_u = f64::NEG_INFINITY;
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for &p in sample_pts {
            let ru = p.x * c - p.y * s;
            let rv = p.x * s + p.y * c;
            min_u = min_u.min(ru);
            max_u = max_u.max(ru);
            min_v = min_v.min(rv);
            max_v = max_v.max(rv);
        }
        let w = (max_u - min_u).max(1e-5);
        let h = (max_v - min_v).max(1e-5);
        let area = w * h;
        if area < best_area {
            best_area = area;
            best_angle = ang;
            best_bounds = (min_u, min_v, w, h);
        }
    }

    let (s, c) = best_angle.sin_cos();
    let (min_u, min_v, mut w, mut h) = best_bounds;
    let flip_wh = h > w;
    if flip_wh {
        std::mem::swap(&mut w, &mut h);
    }
    for tri_uv in &mut raw_uvs {
        for uv in tri_uv.iter_mut() {
            let ru = uv.x * c - uv.y * s - min_u;
            let rv = uv.x * s + uv.y * c - min_v;
            *uv = if flip_wh {
                Vec2::new(rv, ru)
            } else {
                Vec2::new(ru, rv)
            };
        }
    }

    TriChart {
        tris,
        local_uvs: raw_uvs,
        w,
        h,
        uv_area,
    }
}

/// Recursively split low-fill hollow, L-shaped, U-shaped, or crescent UV charts along OBB axes
/// whenever splitting slashes combined OBB area by >= 14%. Groups triangles by original `PolyMesh`
/// face so quad/ngon faces stay unsplit across charts.
fn split_low_fill_chart(
    ch: TriChart,
    tri_face: &[usize],
    fill_thresh: f64,
    depth: usize,
    out: &mut Vec<TriChart>,
) {
    let obb_area = (ch.w * ch.h).max(1e-10);
    let fill = ch.uv_area / obb_area;
    if depth == 0 || ch.tris.len() < 4 || fill >= fill_thresh {
        out.push(ch);
        return;
    }

    // Precompute average UV centroid per PolyMesh face so all triangles of a quad/ngon go together
    let mut face_centroid: HashMap<usize, (f64, f64, usize)> = HashMap::new();
    for (&ti, uvs) in ch.tris.iter().zip(ch.local_uvs.iter()) {
        let fi = tri_face[ti];
        let cx = (uvs[0].x + uvs[1].x + uvs[2].x) / 3.0;
        let cy = (uvs[0].y + uvs[1].y + uvs[2].y) / 3.0;
        let entry = face_centroid.entry(fi).or_insert((0.0, 0.0, 0));
        entry.0 += cx;
        entry.1 += cy;
        entry.2 += 1;
    }

    let mut best_area = obb_area * 0.86;
    let mut best_pair: Option<(TriChart, TriChart)> = None;

    for &(axis_v, frac) in &[(false, 0.35), (false, 0.50), (false, 0.65), (true, 0.50)] {
        let cut = if axis_v { ch.h * frac } else { ch.w * frac };
        let mut lt = Vec::new();
        let mut lu = Vec::new();
        let mut rt = Vec::new();
        let mut ru = Vec::new();
        for (&ti, &uvs) in ch.tris.iter().zip(ch.local_uvs.iter()) {
            let fi = tri_face[ti];
            let (sx, sy, cnt) = face_centroid[&fi];
            let c = if axis_v {
                sy / cnt as f64
            } else {
                sx / cnt as f64
            };
            if c <= cut {
                lt.push(ti);
                lu.push(uvs);
            } else {
                rt.push(ti);
                ru.push(uvs);
            }
        }
        if lt.len() < 2 || rt.len() < 2 {
            continue;
        }
        let lc = build_obb_chart(lt, lu);
        let rc = build_obb_chart(rt, ru);
        let comb = lc.w * lc.h + rc.w * rc.h;
        if comb < best_area {
            best_area = comb;
            best_pair = Some((lc, rc));
        }
    }

    if let Some((lc, rc)) = best_pair {
        split_low_fill_chart(lc, tri_face, fill_thresh, depth - 1, out);
        split_low_fill_chart(rc, tri_face, fill_thresh, depth - 1, out);
    } else {
        out.push(ch);
    }
}

/// Above this many charts the exact packer, whose time grows with the square of the count, gives
/// way to rows.
const MAX_EXACT_CHARTS: usize = 300;

fn pack_charts(
    charts: &[TriChart],
    order: &[usize],
    side: f64,
    margin: f64,
    rule: PackRule,
) -> Option<Vec<Placement>> {
    if charts.len() > MAX_EXACT_CHARTS {
        pack_rows(charts, side, margin)
    } else {
        pack_maxrects(charts, order, side, margin, rule)
    }
}

/// Lay the charts out in rows, tallest first, with the same gaps as `pack_maxrects`.
fn pack_rows(charts: &[TriChart], side: f64, margin: f64) -> Option<Vec<Placement>> {
    let pad = margin * side;
    let end = side - pad * 0.5 + 1e-7;
    let mut order: Vec<usize> = (0..charts.len()).collect();
    order.sort_by(|&a, &b| charts[b].h.total_cmp(&charts[a].h).then(a.cmp(&b)));
    let mut placements = vec![
        Placement {
            x: 0.0,
            y: 0.0,
            rotated: false,
        };
        charts.len()
    ];
    let (mut x, mut y, mut row_h) = (pad, pad, 0.0_f64);
    for ci in order {
        let ch = &charts[ci];
        if x + ch.w > end {
            (x, y, row_h) = (pad, y + row_h + pad, 0.0);
        }
        if x + ch.w > end || y + ch.h > end {
            return None;
        }
        (placements[ci].x, placements[ci].y) = (x, y);
        x += ch.w + pad;
        row_h = row_h.max(ch.h);
    }
    Some(placements)
}

/// MaxRects bin packer supporting `Bssf`, `Baf`, `Blsf`, and `ContactBl` with 90° rotation.
fn pack_maxrects(
    charts: &[TriChart],
    order: &[usize],
    side: f64,
    margin: f64,
    rule: PackRule,
) -> Option<Vec<Placement>> {
    let pad = margin * side;
    if side <= 2.0 * pad + 1e-6 {
        return None;
    }
    let mut free = vec![Rect {
        x: pad,
        y: pad,
        w: side - pad,
        h: side - pad,
    }];
    let mut placements = vec![
        Placement {
            x: 0.0,
            y: 0.0,
            rotated: false,
        };
        charts.len()
    ];

    let score_fit = |fr: Rect, rw: f64, rh: f64| -> (f64, f64) {
        let lh = (fr.w - rw).abs();
        let lv = (fr.h - rh).abs();
        match rule {
            PackRule::Bssf => (lh.min(lv), lh.max(lv)),
            PackRule::Baf => (fr.w * fr.h - rw * rh, lh.min(lv)),
            PackRule::Blsf => (lh.max(lv), lh.min(lv)),
            PackRule::ContactBl => (fr.y + rh, fr.x),
        }
    };

    for &ci in order {
        let ch = &charts[ci];
        let rw = ch.w + pad;
        let rh = ch.h + pad;

        let mut best_score = (f64::INFINITY, f64::INFINITY);
        let mut best_rect: Option<(Rect, bool)> = None;

        for &fr in &free {
            if rw <= fr.w + 1e-9 && rh <= fr.h + 1e-9 {
                let sc = score_fit(fr, rw, rh);
                if sc < best_score {
                    best_score = sc;
                    best_rect = Some((
                        Rect {
                            x: fr.x,
                            y: fr.y,
                            w: rw,
                            h: rh,
                        },
                        false,
                    ));
                }
            }
            if rh <= fr.w + 1e-9 && rw <= fr.h + 1e-9 {
                let sc = score_fit(fr, rh, rw);
                if sc < best_score {
                    best_score = sc;
                    best_rect = Some((
                        Rect {
                            x: fr.x,
                            y: fr.y,
                            w: rh,
                            h: rw,
                        },
                        true,
                    ));
                }
            }
        }

        let (placed, rotated) = best_rect?;
        let content_w = if rotated { ch.h } else { ch.w };
        let content_h = if rotated { ch.w } else { ch.h };
        if placed.x + content_w > side - pad * 0.5 + 1e-7
            || placed.y + content_h > side - pad * 0.5 + 1e-7
        {
            return None;
        }
        placements[ci] = Placement {
            x: placed.x,
            y: placed.y,
            rotated,
        };

        let mut next_free = Vec::with_capacity(free.len() + 4);
        for &fr in &free {
            if !rects_intersect(fr, placed) {
                next_free.push(fr);
                continue;
            }
            if placed.x > fr.x + 1e-9 && placed.x < fr.x + fr.w {
                next_free.push(Rect {
                    x: fr.x,
                    y: fr.y,
                    w: placed.x - fr.x,
                    h: fr.h,
                });
            }
            if placed.x + placed.w < fr.x + fr.w - 1e-9 {
                let nx = placed.x + placed.w;
                next_free.push(Rect {
                    x: nx,
                    y: fr.y,
                    w: fr.x + fr.w - nx,
                    h: fr.h,
                });
            }
            if placed.y > fr.y + 1e-9 && placed.y < fr.y + fr.h {
                next_free.push(Rect {
                    x: fr.x,
                    y: fr.y,
                    w: fr.w,
                    h: placed.y - fr.y,
                });
            }
            if placed.y + placed.h < fr.y + fr.h - 1e-9 {
                let ny = placed.y + placed.h;
                next_free.push(Rect {
                    x: fr.x,
                    y: ny,
                    w: fr.w,
                    h: fr.y + fr.h - ny,
                });
            }
        }

        free.clear();
        for (i, &a) in next_free.iter().enumerate() {
            if a.w <= 1e-7 || a.h <= 1e-7 {
                continue;
            }
            let mut contained = false;
            for (j, &b) in next_free.iter().enumerate() {
                if i != j && rect_contains(b, a) && (!rect_contains(a, b) || j < i) {
                    contained = true;
                    break;
                }
            }
            if !contained {
                free.push(a);
            }
        }
    }

    Some(placements)
}

fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w - 1e-9
        && a.x + a.w > b.x + 1e-9
        && a.y < b.y + b.h - 1e-9
        && a.y + a.h > b.y + 1e-9
}

fn rect_contains(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x + 1e-9
        && outer.y <= inner.y + 1e-9
        && outer.x + outer.w >= inner.x + inner.w - 1e-9
        && outer.y + outer.h >= inner.y + inner.h - 1e-9
}

/// Andrew's monotone chain 2D convex hull for exact minimum-area OBB alignment.
fn convex_hull_2d(points: &[Vec2]) -> Vec<Vec2> {
    if points.len() <= 3 {
        return points.to_vec();
    }
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);

    let mut lower = Vec::with_capacity(pts.len());
    for &p in &pts {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 1e-12
        {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::with_capacity(pts.len());
    for &p in pts.iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 1e-12
        {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Fold-safe local-global 2D ARAP (As-Rigid-As-Possible) isometric relaxation for curved charts.
fn relax_chart_arap(
    verts: &[Vec3],
    tris: &[[usize; 3]],
    c_tris: &[usize],
    raw_uvs: &mut [[Vec2; 3]],
    iters: usize,
) {
    let mut v_to_local: HashMap<usize, usize> = HashMap::with_capacity(c_tris.len() * 2);
    let mut u_pos: Vec<Vec2> = Vec::new();
    let mut local_tris: Vec<[usize; 3]> = Vec::with_capacity(c_tris.len());
    let mut iso_tris: Vec<[Vec2; 3]> = Vec::with_capacity(c_tris.len());
    let mut weights: Vec<f64> = Vec::with_capacity(c_tris.len());

    let signed_area2 =
        |a: Vec2, b: Vec2, c: Vec2| -> f64 { (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) };

    let init_sign: f64 = raw_uvs
        .iter()
        .map(|u| signed_area2(u[0], u[1], u[2]))
        .sum();
    if init_sign.abs() < 1e-12 {
        return;
    }
    let flip_iso = init_sign < 0.0;

    for (idx, &ti) in c_tris.iter().enumerate() {
        let t = tris[ti];
        let mut lt = [0usize; 3];
        for (k, slot) in lt.iter_mut().enumerate() {
            let lv = *v_to_local.entry(t[k]).or_insert_with(|| {
                let id = u_pos.len();
                u_pos.push(raw_uvs[idx][k]);
                id
            });
            *slot = lv;
        }
        local_tris.push(lt);

        let p0 = verts[t[0]];
        let e1 = verts[t[1]] - p0;
        let e2 = verts[t[2]] - p0;
        let l1 = e1.len();
        let area3 = 0.5 * e1.cross(e2).len();
        if l1 < 1e-10 || area3 < 1e-12 {
            iso_tris.push([Vec2::ZERO, Vec2::ZERO, Vec2::ZERO]);
            weights.push(0.0);
        } else {
            let x2 = e1.dot(e2) / l1;
            let y2_abs = (2.0 * area3 / l1).max(1e-10);
            let y2 = if flip_iso { -y2_abs } else { y2_abs };
            iso_tris.push([Vec2::ZERO, Vec2::new(l1, 0.0), Vec2::new(x2, y2)]);
            weights.push(area3);
        }
    }

    let nv = u_pos.len();
    if nv < 3 {
        return;
    }

    let mut acc_x = vec![0.0_f64; nv];
    let mut acc_y = vec![0.0_f64; nv];
    let mut acc_w = vec![0.0_f64; nv];

    for _ in 0..iters {
        acc_x.fill(0.0);
        acc_y.fill(0.0);
        acc_w.fill(0.0);

        for (i, &lt) in local_tris.iter().enumerate() {
            let w = weights[i];
            if w <= 0.0 {
                continue;
            }
            let q = iso_tris[i];
            let u = [u_pos[lt[0]], u_pos[lt[1]], u_pos[lt[2]]];
            let qcx = (q[0].x + q[1].x + q[2].x) / 3.0;
            let qcy = (q[0].y + q[1].y + q[2].y) / 3.0;
            let ucx = (u[0].x + u[1].x + u[2].x) / 3.0;
            let ucy = (u[0].y + u[1].y + u[2].y) / 3.0;

            let mut c_sum = 0.0;
            let mut s_sum = 0.0;
            for k in 0..3 {
                let qx = q[k].x - qcx;
                let qy = q[k].y - qcy;
                let ux = u[k].x - ucx;
                let uy = u[k].y - ucy;
                c_sum += qx * ux + qy * uy;
                s_sum += qx * uy - qy * ux;
            }
            let norm = (c_sum * c_sum + s_sum * s_sum).sqrt();
            if norm < 1e-12 {
                continue;
            }
            let cos_t = c_sum / norm;
            let sin_t = s_sum / norm;

            for k in 0..3 {
                let qx = q[k].x - qcx;
                let qy = q[k].y - qcy;
                let tx = ucx + cos_t * qx - sin_t * qy;
                let ty = ucy + sin_t * qx + cos_t * qy;
                let v = lt[k];
                acc_x[v] += w * tx;
                acc_y[v] += w * ty;
                acc_w[v] += w;
            }
        }

        let mut cand = u_pos.clone();
        for v in 0..nv {
            if acc_w[v] > 1e-14 {
                let nx = acc_x[v] / acc_w[v];
                let ny = acc_y[v] / acc_w[v];
                cand[v] = Vec2::new(
                    u_pos[v].x + 0.65 * (nx - u_pos[v].x),
                    u_pos[v].y + 0.65 * (ny - u_pos[v].y),
                );
            }
        }

        let mut ok = true;
        for &lt in &local_tris {
            let a2 = signed_area2(cand[lt[0]], cand[lt[1]], cand[lt[2]]);
            if (!flip_iso && a2 <= 1e-11) || (flip_iso && a2 >= -1e-11) {
                ok = false;
                break;
            }
        }
        if ok {
            u_pos = cand;
        } else {
            break;
        }
    }

    for (i, &lt) in local_tris.iter().enumerate() {
        raw_uvs[i] = [u_pos[lt[0]], u_pos[lt[1]], u_pos[lt[2]]];
    }
}

/// Compute Lengyel / MikkTSpace-compatible per-vertex orthogonalized tangents `[tx, ty, tz, w]`
/// where `w ∈ {-1.0, +1.0}` encodes bitangent handedness `B = w * (N × T)`.
/// `uvs` are as glTF stores them, V down; `B` points up the picture.
///
/// Called on seam-split shading vertices (preserving hard normal seams per Hullyeah PR #8)
/// and **before** vertex-cache reordering (per `zeux/meshoptimizer#527`).
#[must_use]
pub fn compute_triangle_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let n = positions.len();
    let mut tan1 = vec![[0.0_f64; 3]; n];
    let mut tan2 = vec![[0.0_f64; 3]; n];

    for tri in indices.as_chunks::<3>().0 {
        let i0 = tri[0] as usize;
        let i1 = tri[1] as usize;
        let i2 = tri[2] as usize;
        if i0 >= n || i1 >= n || i2 >= n {
            continue;
        }
        let p0 = positions[i0];
        let p1 = positions[i1];
        let p2 = positions[i2];
        let w0 = uvs[i0];
        let w1 = uvs[i1];
        let w2 = uvs[i2];

        let x1 = f64::from(p1[0] - p0[0]);
        let y1 = f64::from(p1[1] - p0[1]);
        let z1 = f64::from(p1[2] - p0[2]);
        let x2 = f64::from(p2[0] - p0[0]);
        let y2 = f64::from(p2[1] - p0[1]);
        let z2 = f64::from(p2[2] - p0[2]);

        let s1 = f64::from(w1[0] - w0[0]);
        let t1 = f64::from(w1[1] - w0[1]);
        let s2 = f64::from(w2[0] - w0[0]);
        let t2 = f64::from(w2[1] - w0[1]);

        let denom = s1 * t2 - s2 * t1;
        if denom.abs() <= 1e-12 {
            continue;
        }
        let r = 1.0 / denom;
        let sdir = [
            (t2 * x1 - t1 * x2) * r,
            (t2 * y1 - t1 * y2) * r,
            (t2 * z1 - t1 * z2) * r,
        ];
        let tdir = [
            (s1 * x2 - s2 * x1) * r,
            (s1 * y2 - s2 * y1) * r,
            (s1 * z2 - s2 * z1) * r,
        ];

        for idx in [i0, i1, i2] {
            for k in 0..3 {
                tan1[idx][k] += sdir[k];
                tan2[idx][k] += tdir[k];
            }
        }
    }

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let nv = Vec3::new(
            f64::from(normals[i][0]),
            f64::from(normals[i][1]),
            f64::from(normals[i][2]),
        );
        let n_unit = if nv.len_sq() > 1e-12 {
            nv.normalized()
        } else {
            Vec3::Y
        };
        let t_raw = Vec3::new(tan1[i][0], tan1[i][1], tan1[i][2]);
        let t_orth = t_raw - n_unit * n_unit.dot(t_raw);
        let (t_unit, handedness) = if t_orth.len_sq() > 1e-12 {
            let tu = t_orth.normalized();
            let b_raw = Vec3::new(tan2[i][0], tan2[i][1], tan2[i][2]);
            // glTF's V runs down the picture, a normal map's green points up it.
            let w = if n_unit.cross(tu).dot(b_raw) > 0.0 {
                -1.0_f32
            } else {
                1.0_f32
            };
            (tu, w)
        } else {
            let fallback_ref = if n_unit.y.abs() < 0.9 {
                Vec3::Y
            } else {
                Vec3::X
            };
            let tu = fallback_ref.cross(n_unit).normalized();
            (tu, 1.0_f32)
        };
        out.push([t_unit.x as f32, t_unit.y as f32, t_unit.z as f32, handedness]);
    }
    out
}
