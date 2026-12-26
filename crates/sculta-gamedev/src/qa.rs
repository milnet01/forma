//! Deterministic 8-check Game-Readiness QA Gate (`sculta-gamedev check`).
//!
//! Catches the real-world engine import bugs before an asset ever reaches Godot, Unity, Unreal,
//! Three.js, or Bevy:
//! 1. `tri_budget` — triangle count vs engine/custom budget.
//! 2. `draw_calls` — distinct material primitive count vs draw-call budget.
//! 3. `watertight_manifold` — non-manifold edges & open boundary edges.
//! 4. `degenerate_tris` — zero-area / needle triangles that break physics & tangent spaces.
//! 5. `uv_texel_density` — UV coverage & texel density variance ratio.
//! 6. `vertex_cache_acmr` — post-transform vertex cache efficiency (ACMR) & Forsyth savings.
//! 7. `scale_sanity` — realistic metric bounding box (`1 mm` to `100 m`) so assets aren't imported 100x too big/small.
//! 8. `pivot_grounding` — checks whether the asset sits cleanly on `Z = 0` or is centered near origin.

use crate::engine::GameEngine;
use crate::pack_glb::merge_scene_in_meters;
use crate::uvs::{measure_texel_density, project_box_uv0};
use crate::vcache::{analyze_vertex_cache, optimize_vertex_cache};
use crate::{GameError, Result};
use sculta_core::invariants::MeshInvariants;
use sculta_core::{PolyMesh, Scene};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaCheck {
    pub id: String,
    pub status: QaStatus,
    pub summary: String,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaOptions {
    pub engine: GameEngine,
    pub max_tris: usize,
    pub max_draw_calls: usize,
    /// Fail if pivot `min_z` deviates from `0.0` by more than this (in meters) when `require_grounded` is true.
    pub require_grounded: bool,
    pub ground_tolerance_m: f64,
    pub max_acmr_warn: f64,
}

impl QaOptions {
    #[must_use]
    pub fn for_engine(engine: GameEngine) -> Self {
        let preset = engine.preset();
        Self {
            engine,
            max_tris: preset.default_tri_budget,
            max_draw_calls: preset.default_max_draw_calls,
            require_grounded: false,
            ground_tolerance_m: 0.02,
            max_acmr_warn: 1.35,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaStats {
    pub vertices: usize,
    pub triangles: usize,
    pub draw_calls: usize,
    pub watertight: bool,
    pub non_manifold_edges: usize,
    pub boundary_edges: usize,
    pub degenerate_tris: usize,
    pub bbox_min: [f64; 3],
    pub bbox_max: [f64; 3],
    pub bbox_size: [f64; 3],
    pub acmr_raw: f64,
    pub acmr_optimized: f64,
    pub has_existing_uvs: bool,
    pub uv_variance_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameQaReport {
    pub engine: GameEngine,
    pub passed: bool,
    pub fail_count: usize,
    pub warn_count: usize,
    pub stats: QaStats,
    pub checks: Vec<QaCheck>,
}

/// Run the 8-check Game-Readiness QA Gate on a single `PolyMesh`.
pub fn audit_game_mesh(mesh: &PolyMesh, opts: &QaOptions) -> Result<GameQaReport> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err(GameError::InvalidGeometry(
            "cannot run QA check on empty mesh".into(),
        ));
    }

    let inv = MeshInvariants::compute(mesh);
    let mut indices = Vec::new();
    let mut degenerate_tris = 0usize;
    let mut used_mats: HashSet<u16> = HashSet::new();

    for (fi, f) in mesh.faces.iter().enumerate() {
        used_mats.insert(f.mat_id);
        for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
            let v0 = f.verts[c0];
            let v1 = f.verts[c1];
            let v2 = f.verts[c2];
            let p0 = mesh.verts[v0];
            let p1 = mesh.verts[v1];
            let p2 = mesh.verts[v2];
            let area = 0.5 * (p1 - p0).cross(p2 - p0).len();
            if area <= 1e-10 {
                degenerate_tris += 1;
            }
            indices.push(v0 as u32);
            indices.push(v1 as u32);
            indices.push(v2 as u32);
        }
    }

    let tri_count = indices.len() / 3;
    let draw_calls = used_mats.len().max(1);

    let raw_vc = analyze_vertex_cache(&indices, mesh.verts.len(), 32);
    let opt_idx = optimize_vertex_cache(&indices, mesh.verts.len());
    let opt_vc = analyze_vertex_cache(&opt_idx, mesh.verts.len(), 32);

    let has_existing_uvs = mesh
        .faces
        .iter()
        .all(|f| f.uvs.len() == f.verts.len() && !f.uvs.is_empty());
    let uvs_to_measure: Vec<Vec<[f32; 2]>> = if has_existing_uvs {
        mesh.faces.iter().map(|f| f.uvs.clone()).collect()
    } else {
        project_box_uv0(mesh, opts.engine.preset().default_box_uv_meters)
    };
    let td = measure_texel_density(mesh, &uvs_to_measure, 1024);

    let size = [
        inv.bbox_max[0] - inv.bbox_min[0],
        inv.bbox_max[1] - inv.bbox_min[1],
        inv.bbox_max[2] - inv.bbox_min[2],
    ];
    let max_extent = size[0].max(size[1]).max(size[2]);

    let mut checks = Vec::with_capacity(8);

    // 1. Triangle budget
    checks.push(if tri_count <= opts.max_tris {
        QaCheck {
            id: "tri_budget".into(),
            status: QaStatus::Pass,
            summary: format!("{tri_count} tris <= {} budget ({})", opts.max_tris, opts.engine.as_str()),
            hint: None,
        }
    } else {
        QaCheck {
            id: "tri_budget".into(),
            status: QaStatus::Fail,
            summary: format!("{tri_count} tris exceeds {} budget", opts.max_tris),
            hint: Some("Use `sculta-gamedev lods` or `sculta-gamedev compile --lods 0.5,0.25` to reduce triangle count.".into()),
        }
    });

    // 2. Draw calls (distinct materials)
    checks.push(if draw_calls <= opts.max_draw_calls {
        QaCheck {
            id: "draw_calls".into(),
            status: QaStatus::Pass,
            summary: format!("{draw_calls} material draw call(s) <= {}", opts.max_draw_calls),
            hint: None,
        }
    } else {
        QaCheck {
            id: "draw_calls".into(),
            status: QaStatus::Fail,
            summary: format!("{draw_calls} material draw calls exceeds {} budget", opts.max_draw_calls),
            hint: Some("Consolidate materials or bake vertex colors (`--bake-ao`) into a single shared material.".into()),
        }
    });

    // 3. Watertight / manifold
    checks.push(if inv.is_valid_solid() {
        QaCheck {
            id: "watertight_manifold".into(),
            status: QaStatus::Pass,
            summary: "Watertight manifold (NM=0, B=0)".into(),
            hint: None,
        }
    } else {
        QaCheck {
            id: "watertight_manifold".into(),
            status: QaStatus::Fail,
            summary: format!(
                "Non-watertight mesh (non_manifold_edges={}, boundary_edges={})",
                inv.non_manifold_edges, inv.boundary_edges
            ),
            hint: Some("Fix open seams or non-manifold edges before generating lightmaps or convex colliders.".into()),
        }
    });

    // 4. Degenerate triangles
    checks.push(if degenerate_tris == 0 {
        QaCheck {
            id: "degenerate_tris".into(),
            status: QaStatus::Pass,
            summary: "0 degenerate triangles".into(),
            hint: None,
        }
    } else {
        QaCheck {
            id: "degenerate_tris".into(),
            status: QaStatus::Warn,
            summary: format!("{degenerate_tris} degenerate/sliver triangle(s) detected"),
            hint: Some("Clean tiny bevel slivers or decimate slightly to avoid physics/tangent artifacts.".into()),
        }
    });

    // 5. UV coverage & texel density
    checks.push(if !has_existing_uvs {
        QaCheck {
            id: "uv_texel_density".into(),
            status: QaStatus::Warn,
            summary: format!(
                "No authored UV0; world-scale box projection yields {:.0} px/m (variance {:.2}x)",
                td.median_px_per_m, td.variance_ratio
            ),
            hint: Some("Run `sculta-gamedev compile` to bake world-scale UV0 + lightmap UV1 automatically.".into()),
        }
    } else if td.variance_ratio > 2.5 || td.degenerate_uv_tris > 0 {
        QaCheck {
            id: "uv_texel_density".into(),
            status: QaStatus::Warn,
            summary: format!(
                "Uneven UV texel density ({:.0}..{:.0} px/m, ratio {:.2}x, {} zero-area UV tris)",
                td.min_px_per_m, td.max_px_per_m, td.variance_ratio, td.degenerate_uv_tris
            ),
            hint: Some("Re-project with `--box-uv 1.0` for uniform world-scale texel density.".into()),
        }
    } else {
        QaCheck {
            id: "uv_texel_density".into(),
            status: QaStatus::Pass,
            summary: format!(
                "Uniform UV0 ({:.0} px/m median, {:.2}x variance)",
                td.median_px_per_m, td.variance_ratio
            ),
            hint: None,
        }
    });

    // 6. Vertex cache ACMR
    checks.push(if raw_vc.acmr <= opts.max_acmr_warn {
        QaCheck {
            id: "vertex_cache_acmr".into(),
            status: QaStatus::Pass,
            summary: format!(
                "ACMR {:.2} (Forsyth optimized: {:.2})",
                raw_vc.acmr, opt_vc.acmr
            ),
            hint: None,
        }
    } else {
        QaCheck {
            id: "vertex_cache_acmr".into(),
            status: QaStatus::Warn,
            summary: format!(
                "Raw ACMR {:.2} > {:.2} (Forsyth reduces to {:.2})",
                raw_vc.acmr, opts.max_acmr_warn, opt_vc.acmr
            ),
            hint: Some("Compile with `sculta-gamedev compile` (Forsyth vertex cache optimization enabled by default).".into()),
        }
    });

    // 7. Scale sanity (1 mm to 200 m)
    checks.push(if (0.001..=200.0).contains(&max_extent) {
        QaCheck {
            id: "scale_sanity".into(),
            status: QaStatus::Pass,
            summary: format!(
                "Extent [{:.3}, {:.3}, {:.3}] m within game-scale bounds",
                size[0], size[1], size[2]
            ),
            hint: None,
        }
    } else {
        QaCheck {
            id: "scale_sanity".into(),
            status: QaStatus::Warn,
            summary: format!(
                "Suspicious max extent {:.4} m (expected 0.001 m..200 m)",
                max_extent
            ),
            hint: Some("Verify units (glTF uses meters; millimeter CAD parts should be scaled by 0.001).".into()),
        }
    });

    // 8. Pivot grounding
    let min_z_abs = inv.bbox_min[2].abs();
    checks.push(if min_z_abs <= opts.ground_tolerance_m {
        QaCheck {
            id: "pivot_grounding".into(),
            status: QaStatus::Pass,
            summary: format!("Grounded at Z={:.4} m", inv.bbox_min[2]),
            hint: None,
        }
    } else if opts.require_grounded {
        QaCheck {
            id: "pivot_grounding".into(),
            status: QaStatus::Fail,
            summary: format!(
                "Pivot not grounded: min Z = {:.4} m (tol {:.3} m)",
                inv.bbox_min[2], opts.ground_tolerance_m
            ),
            hint: Some("Compile with `--pivot bottom_center` to snap base to Z=0.".into()),
        }
    } else {
        QaCheck {
            id: "pivot_grounding".into(),
            status: QaStatus::Warn,
            summary: format!("Base sits at Z={:.4} m (not grounded on Z=0)", inv.bbox_min[2]),
            hint: Some("Use `--pivot bottom_center` for grounded props or `--pivot center` for pickups.".into()),
        }
    });

    let fail_count = checks.iter().filter(|c| c.status == QaStatus::Fail).count();
    let warn_count = checks.iter().filter(|c| c.status == QaStatus::Warn).count();

    Ok(GameQaReport {
        engine: opts.engine,
        passed: fail_count == 0,
        fail_count,
        warn_count,
        stats: QaStats {
            vertices: mesh.verts.len(),
            triangles: tri_count,
            draw_calls,
            watertight: inv.is_valid_solid(),
            non_manifold_edges: inv.non_manifold_edges,
            boundary_edges: inv.boundary_edges,
            degenerate_tris,
            bbox_min: inv.bbox_min,
            bbox_max: inv.bbox_max,
            bbox_size: size,
            acmr_raw: raw_vc.acmr,
            acmr_optimized: opt_vc.acmr,
            has_existing_uvs,
            uv_variance_ratio: td.variance_ratio,
        },
        checks,
    })
}

/// Run the 8-check Game-Readiness QA Gate across all parts of a Sculta `Scene`.
pub fn audit_game_scene(scene: &Scene, opts: &QaOptions) -> Result<GameQaReport> {
    audit_game_mesh(&merge_scene_in_meters(scene)?, opts)
}
