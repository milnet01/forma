//! Subtractive / CNC machinability DFM auditor powered by `sculta-core`'s exact
//! [`sculta_core::AnalyticSurface`] table and [`sculta_core::features::extract_features`].
//!
//! Runs 6 deterministic checks in millimetres:
//! 1. `watertight_solid` — Closed manifold solid check.
//! 2. `bore_depth_ratio` — Drill L/D aspect ratio (`<= 4×` pass, `<= 8×` warn, `> 8×` fail).
//! 3. `internal_corner_radius` — Concave vertical corner radii vs minimum endmill radius (sharp 90° internal pocket corners fail on 3-axis/5-axis mills).
//! 4. `thin_wall_chatter` — Opposite-wall thickness vs material machining floor (`alu6061` 0.8 mm, `steel304` 0.5 mm, `delrin` 1.5 mm).
//! 5. `standard_drill_size` — Checks circular bores against common metric drill sizes (warns on odd custom diameters).
//! 6. `setup_accessibility` — Estimates required fixture setups from distinct bore & planar approach axes.

use crate::{CadError, Result};
use sculta_core::analytic::AnalyticSurface;
use sculta_core::features::extract_features;
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::{PolyMesh, Scene, Unit};
use serde::Serialize;

/// Supported CNC machine classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CncMachine {
    ThreeAxis,
    FiveAxis,
    Lathe,
}

impl CncMachine {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "3axis" | "3-axis" | "vmc" | "mill" => Ok(Self::ThreeAxis),
            "5axis" | "5-axis" | "trunnion" => Ok(Self::FiveAxis),
            "lathe" | "turning" | "swiss" => Ok(Self::Lathe),
            other => Err(CadError::InvalidOption(format!(
                "unknown CNC machine '{other}' (use 3axis, 5axis, or lathe)"
            ))),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ThreeAxis => "3-axis VMC",
            Self::FiveAxis => "5-axis Mill",
            Self::Lathe => "CNC Lathe",
        }
    }
}

/// Supported CNC stock materials and their minimum safe wall thicknesses (mm).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CncMaterial {
    Alu6061,
    Steel304,
    Brass360,
    Delrin,
}

impl CncMaterial {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "alu6061" | "al6061" | "aluminum" | "aluminium" => Ok(Self::Alu6061),
            "steel304" | "steel" | "ss304" => Ok(Self::Steel304),
            "brass360" | "brass" => Ok(Self::Brass360),
            "delrin" | "pom" | "acetal" | "plastic" => Ok(Self::Delrin),
            other => Err(CadError::InvalidOption(format!(
                "unknown CNC material '{other}' (use alu6061, steel304, brass360, or delrin)"
            ))),
        }
    }

    pub fn min_wall_mm(self) -> f64 {
        match self {
            Self::Steel304 => 0.5,
            Self::Alu6061 | Self::Brass360 => 0.8,
            Self::Delrin => 1.5,
        }
    }
}

/// Configuration for [`audit_cnc_mesh`] / [`audit_cnc_scene`].
#[derive(Debug, Clone, Copy)]
pub struct CncOptions {
    pub machine: CncMachine,
    pub material: CncMaterial,
    /// Minimum endmill radius (mm) expected for internal pocket corners (default `1.0` mm = Ø2 mm endmill).
    pub min_endmill_radius_mm: f64,
    /// Scale multiplier to convert mesh coordinates into millimetres (default `1.0`).
    pub scale_to_mm: f64,
}

impl Default for CncOptions {
    fn default() -> Self {
        Self {
            machine: CncMachine::ThreeAxis,
            material: CncMaterial::Alu6061,
            min_endmill_radius_mm: 1.0,
            scale_to_mm: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CncCheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
pub struct CncCheck {
    pub id: &'static str,
    pub status: CncCheckStatus,
    pub summary: String,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CncReport {
    pub part_name: String,
    pub machine: CncMachine,
    pub material: CncMaterial,
    pub overall: CncCheckStatus,
    pub size_mm: [f64; 3],
    pub bore_count: usize,
    pub estimated_setups: usize,
    pub checks: Vec<CncCheck>,
}

/// Audit a single [`PolyMesh`] for CNC machinability.
pub fn audit_cnc_mesh(part_name: &str, mesh: &PolyMesh, opts: CncOptions) -> Result<CncReport> {
    if mesh.verts.is_empty() || mesh.faces.is_empty() {
        return Err(CadError::InvalidGeometry(format!(
            "cannot run CNC DFM on empty mesh '{part_name}'"
        )));
    }
    let mut scaled = mesh.clone();
    if opts.scale_to_mm.is_finite()
        && opts.scale_to_mm > 0.0
        && (opts.scale_to_mm - 1.0).abs() > 1e-12
    {
        scaled.scale(Vec3::splat(opts.scale_to_mm));
    }

    let inv = MeshInvariants::compute(&scaled);
    let feats = extract_features(&scaled);
    let mut checks = Vec::with_capacity(6);

    // 1. Watertight solid
    checks.push(if inv.is_valid_solid() {
        CncCheck {
            id: "watertight_solid",
            status: CncCheckStatus::Pass,
            summary: format!("closed manifold solid (V={}, F={})", scaled.verts.len(), scaled.faces.len()),
            hint: None,
        }
    } else {
        CncCheck {
            id: "watertight_solid",
            status: CncCheckStatus::Fail,
            summary: format!(
                "non-watertight mesh (boundary={}, non_manifold={})",
                inv.boundary_edges, inv.non_manifold_edges
            ),
            hint: Some("CAM toolpaths require a watertight closed solid; repair open seams first".into()),
        }
    });

    // 2. Bore L/D depth ratio
    let bores: Vec<_> = feats.cylinders.iter().filter(|c| c.kind == "bore").collect();
    let mut max_ld = 0.0f64;
    let mut worst_bore_desc = String::new();
    for b in &bores {
        if b.diameter > 1e-6 {
            let ld = b.height / b.diameter;
            if ld > max_ld {
                max_ld = ld;
                worst_bore_desc = format!("Ø{:.2}mm × {:.2}mm deep (L/D={:.1})", b.diameter, b.height, ld);
            }
        }
    }
    checks.push(if bores.is_empty() {
        CncCheck {
            id: "bore_depth_ratio",
            status: CncCheckStatus::Pass,
            summary: "no drilled bores detected".into(),
            hint: None,
        }
    } else if max_ld <= 4.0 {
        CncCheck {
            id: "bore_depth_ratio",
            status: CncCheckStatus::Pass,
            summary: format!("{} bore(s), max L/D={:.2} ({worst_bore_desc})", bores.len(), max_ld),
            hint: None,
        }
    } else if max_ld <= 8.0 {
        CncCheck {
            id: "bore_depth_ratio",
            status: CncCheckStatus::Warn,
            summary: format!("deep bore detected: {worst_bore_desc}"),
            hint: Some("L/D > 4 requires peck drilling or parabolic flute drills; keep <= 4x where possible".into()),
        }
    } else {
        CncCheck {
            id: "bore_depth_ratio",
            status: CncCheckStatus::Fail,
            summary: format!("excessive bore aspect ratio: {worst_bore_desc}"),
            hint: Some("widen bore diameter, reduce depth, or drill from both sides".into()),
        }
    });

    // 3. Internal concave corner radii (using exact AnalyticSurface concave cylinders + sharp concave dihedral check)
    let min_concave_r = min_concave_fillet_radius(&scaled);
    let sharp_concave_edges = count_sharp_concave_internal_edges(&scaled);
    checks.push(if let Some(r) = min_concave_r {
        if r + 1e-4 >= opts.min_endmill_radius_mm {
            CncCheck {
                id: "internal_corner_radius",
                status: CncCheckStatus::Pass,
                summary: format!(
                    "smallest internal concave fillet R={:.2}mm >= min tool R={:.2}mm",
                    r, opts.min_endmill_radius_mm
                ),
                hint: None,
            }
        } else {
            CncCheck {
                id: "internal_corner_radius",
                status: CncCheckStatus::Warn,
                summary: format!(
                    "tight internal fillet R={:.2}mm < target endmill R={:.2}mm",
                    r, opts.min_endmill_radius_mm
                ),
                hint: Some(format!(
                    "increase internal corner radius to >= {:.2}mm or use a smaller micro-endmill",
                    opts.min_endmill_radius_mm
                )),
            }
        }
    } else if sharp_concave_edges > 0 && opts.machine != CncMachine::Lathe {
        CncCheck {
            id: "internal_corner_radius",
            status: CncCheckStatus::Warn,
            summary: format!(
                "{sharp_concave_edges} sharp internal concave edge(s) with R=0mm detected"
            ),
            hint: Some(format!(
                "add vertical pocket fillets R >= {:.2}mm (or dogbone relief) because rotating endmills cannot cut sharp 90° internal corners",
                opts.min_endmill_radius_mm
            )),
        }
    } else {
        CncCheck {
            id: "internal_corner_radius",
            status: CncCheckStatus::Pass,
            summary: "no tight or sharp internal pocket corners detected".into(),
            hint: None,
        }
    });

    // 4. Thin-wall CNC chatter risk
    let min_wall_req = opts.material.min_wall_mm();
    checks.push(match &feats.wall_thickness {
        Some(wt) if wt.p01 < min_wall_req * 0.7 => CncCheck {
            id: "thin_wall_chatter",
            status: CncCheckStatus::Fail,
            summary: format!(
                "wall_p01={:.2}mm (min={:.2}mm) is below {:?} CNC minimum {:.2}mm",
                wt.p01, wt.min, opts.material, min_wall_req
            ),
            hint: Some(format!(
                "thicken walls to >= {:.2}mm to avoid deflection and machining chatter",
                min_wall_req
            )),
        },
        Some(wt) if wt.p01 < min_wall_req => CncCheck {
            id: "thin_wall_chatter",
            status: CncCheckStatus::Warn,
            summary: format!(
                "thin wall_p01={:.2}mm approaches {:?} floor {:.2}mm",
                wt.p01, opts.material, min_wall_req
            ),
            hint: Some(format!("target >= {:.2}mm wall thickness for rigid milling", min_wall_req)),
        },
        Some(wt) => CncCheck {
            id: "thin_wall_chatter",
            status: CncCheckStatus::Pass,
            summary: format!(
                "wall_p01={:.2}mm (med={:.2}mm) >= {:?} floor {:.2}mm",
                wt.p01, wt.median, opts.material, min_wall_req
            ),
            hint: None,
        },
        None => CncCheck {
            id: "thin_wall_chatter",
            status: CncCheckStatus::Pass,
            summary: "wall thickness check skipped (insufficient opposing faces)".into(),
            hint: None,
        },
    });

    // 5. Standard metric drill size check
    let non_std: Vec<String> = bores
        .iter()
        .filter(|b| !is_standard_metric_drill(b.diameter))
        .map(|b| format!("Ø{:.3}mm", b.diameter))
        .collect();
    checks.push(if non_std.is_empty() {
        CncCheck {
            id: "standard_drill_size",
            status: CncCheckStatus::Pass,
            summary: if bores.is_empty() {
                "no bores to check".into()
            } else {
                format!("all {} bore(s) match standard metric drill/ream sizes", bores.len())
            },
            hint: None,
        }
    } else {
        CncCheck {
            id: "standard_drill_size",
            status: CncCheckStatus::Warn,
            summary: format!("non-standard bore diameter(s): {}", non_std.join(", ")),
            hint: Some("use standard 0.5mm/1.0mm drill increments or plan helical interpolation / boring bar".into()),
        }
    });

    // 6. Setup / approach-axis count
    let approach_axes = count_distinct_bore_axes(&bores);
    let estimated_setups = match opts.machine {
        CncMachine::FiveAxis => 1.max(if approach_axes > 3 { 2 } else { 1 }),
        CncMachine::Lathe => 1.max(approach_axes),
        CncMachine::ThreeAxis => 1.max(approach_axes),
    };
    checks.push(if estimated_setups <= 2 {
        CncCheck {
            id: "setup_accessibility",
            status: CncCheckStatus::Pass,
            summary: format!(
                "{estimated_setups} estimated setup(s) on {} ({approach_axes} bore axis/axes)",
                opts.machine.label()
            ),
            hint: None,
        }
    } else {
        CncCheck {
            id: "setup_accessibility",
            status: CncCheckStatus::Warn,
            summary: format!(
                "{estimated_setups} setups required on {} ({approach_axes} distinct bore axes)",
                opts.machine.label()
            ),
            hint: Some("align features to fewer orthogonal faces or switch to 5-axis indexing".into()),
        }
    });

    let overall = if checks.iter().any(|c| c.status == CncCheckStatus::Fail) {
        CncCheckStatus::Fail
    } else if checks.iter().any(|c| c.status == CncCheckStatus::Warn) {
        CncCheckStatus::Warn
    } else {
        CncCheckStatus::Pass
    };

    Ok(CncReport {
        part_name: part_name.to_string(),
        machine: opts.machine,
        material: opts.material,
        overall,
        size_mm: feats.size,
        bore_count: bores.len(),
        estimated_setups,
        checks,
    })
}

/// Audit all non-empty parts of a [`Scene`], scaling from `scene.unit` to millimetres automatically
/// unless overridden via `opts.scale_to_mm`.
pub fn audit_cnc_scene(scene: &Scene, mut opts: CncOptions) -> Result<Vec<CncReport>> {
    if (opts.scale_to_mm - 1.0).abs() <= 1e-12 && scene.unit != Unit::Millimeter {
        opts.scale_to_mm = scene.unit.meters_per_unit() * 1000.0;
    }
    let mut reports = Vec::new();
    for name in scene.part_names() {
        if let Ok(part) = scene.get_part(&name) {
            if !part.verts.is_empty() && !part.faces.is_empty() {
                reports.push(audit_cnc_mesh(&name, part, opts)?);
            }
        }
    }
    if reports.is_empty() {
        return Err(CadError::InvalidGeometry("scene contains no parts".into()));
    }
    Ok(reports)
}

fn min_concave_fillet_radius(mesh: &PolyMesh) -> Option<f64> {
    let mut best: Option<f64> = None;
    for f in &mesh.faces {
        let Some(sr) = f.surface else { continue };
        // Concave cylindrical surfaces have `same_sense == false` (inward-pointing normal).
        if sr.same_sense {
            continue;
        }
        if let Some(AnalyticSurface::Cylinder { radius, .. }) = mesh.surfaces.get(sr.id as usize) {
            if radius.is_finite() && *radius > 1e-6 {
                best = Some(best.map_or(*radius, |cur| cur.min(*radius)));
            }
        }
    }
    best
}

fn count_sharp_concave_internal_edges(mesh: &PolyMesh) -> usize {
    let adj = mesh.build_adjacency();
    let mut count = 0usize;
    for (&(u, v), inc) in &adj.edge_faces {
        if inc.len() != 2 {
            continue;
        }
        let (f0, f1) = (inc[0], inc[1]);
        // Only count crisp plane-plane concave junctions (skip curved tessellation edges).
        let is_plane_pair = mesh.faces[f0]
            .surface
            .and_then(|sr| mesh.surfaces.get(sr.id as usize))
            .is_none_or(|s| matches!(s, AnalyticSurface::Plane { .. }))
            && mesh.faces[f1]
                .surface
                .and_then(|sr| mesh.surfaces.get(sr.id as usize))
                .is_none_or(|s| matches!(s, AnalyticSurface::Plane { .. }));
        if !is_plane_pair {
            continue;
        }
        let n0 = mesh.face_normal(f0);
        let n1 = mesh.face_normal(f1);
        if n0.dot(n1) > 0.35 {
            continue;
        }
        // Check concavity: centroid of f1 lies in the +n0 half-space relative to edge midpoint.
        let mid = (mesh.verts[u] + mesh.verts[v]) * 0.5;
        let c1 = mesh.face_centroid(f1);
        if (c1 - mid).dot(n0) > 1e-4 {
            count += 1;
        }
    }
    count
}

fn is_standard_metric_drill(diameter_mm: f64) -> bool {
    if !diameter_mm.is_finite() || diameter_mm <= 0.0 {
        return false;
    }
    // Common metric drill/ream increments: 0.5 mm up to 25 mm, 1.0 mm above.
    let step = if diameter_mm <= 25.0 { 0.5 } else { 1.0 };
    let nearest = (diameter_mm / step).round() * step;
    if (diameter_mm - nearest).abs() <= 0.02 {
        return true;
    }
    // Also accept common ISO metric tap-drill sizes (M2..M12).
    const TAP_DRILLS: [f64; 10] = [1.6, 2.05, 2.5, 3.3, 4.2, 5.0, 6.8, 8.5, 10.2, 12.0];
    TAP_DRILLS
        .iter()
        .any(|&d| (diameter_mm - d).abs() <= 0.03)
}

fn count_distinct_bore_axes(bores: &[&sculta_core::features::CylindricalFeature]) -> usize {
    let mut axes: Vec<Vec3> = Vec::new();
    for b in bores {
        let a = Vec3::from_array(b.axis).normalized();
        if !axes.iter().any(|&prev| prev.dot(a).abs() > 0.995) {
            axes.push(a);
        }
    }
    axes.len()
}
