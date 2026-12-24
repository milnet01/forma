//! Declarative feature & bore metrology verification gate on exported meshes (#881, #882).
//!
//! Combines `sculta_core::features::MeshFeatures` cylindrical bore extraction with active BVH
//! axial (through vs blind depth) and radial diameter probes, plus strict 1-to-1 matching so
//! multiple requirements can never be satisfied by the same hole.

use crate::bvh::TriBvh;
use crate::calibration::{
    resolve_bore_fit, BoreOrientation, FitCalibrationProfile, FitResolution,
};
use sculta_core::features::extract_all_features;
use sculta_core::math::Vec3;
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};
use std::path::Path;

fn default_units_mm() -> String {
    "mm".to_string()
}

fn default_tol_mm() -> f64 {
    0.05
}

/// Least arc a hole must cover: a keyway or a cross-drilling may break the wall, a notch may not pass.
fn default_min_arc_deg() -> f64 {
    300.0
}

/// Largest angle between a hole and its required axis.
const AXIS_TOL_DEG: f64 = 1.0;

fn default_true() -> bool {
    true
}

fn default_axis() -> BoreAxis {
    BoreAxis::Label("z".to_string())
}

fn default_kind() -> BoreKind {
    BoreKind::Through
}

/// Bore axis specification: `"x" | "y" | "z"` (case-insensitive) or a 3D unit vector `[ax, ay, az]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BoreAxis {
    Label(String),
    Vector([f64; 3]),
}

impl BoreAxis {
    pub fn to_unit_vec(&self) -> Result<Vec3, String> {
        let v = match self {
            Self::Label(s) => match s.trim().to_ascii_lowercase().as_str() {
                "x" | "+x" | "-x" => Vec3::X,
                "y" | "+y" | "-y" => Vec3::Y,
                "z" | "+z" | "-z" => Vec3::Z,
                other => {
                    return Err(format!(
                        "invalid bore axis '{other}' (expected x, y, z, or [ax, ay, az])"
                    ))
                }
            },
            Self::Vector([x, y, z]) => Vec3::new(*x, *y, *z),
        };
        if !v.is_finite() || v.len_sq() <= 1e-18 {
            return Err("bore axis vector must be finite and non-zero".into());
        }
        Ok(v.normalized())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoreKind {
    Through,
    Blind,
}

impl BoreKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Through => "through",
            Self::Blind => "blind",
        }
    }
}

/// Declarative bore verification requirement in the exported coordinate frame (mm).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoreRequirement {
    pub id: String,
    #[serde(default = "default_axis")]
    pub axis: BoreAxis,
    /// Expected bore center in mm: `[u, v]` (e.g. `[x, y]` for Z-axis bores) or `[x, y, z]`.
    pub center_mm: Vec<f64>,
    #[serde(default = "default_tol_mm")]
    pub pos_tol_mm: f64,
    /// Explicit expected bore diameter in mm (optional when `nominal_shaft_diameter_mm` is set).
    #[serde(default)]
    pub diameter_mm: Option<f64>,
    /// Optional nominal mating shaft diameter in mm for calibrated fit resolution (#882).
    #[serde(default)]
    pub nominal_shaft_diameter_mm: Option<f64>,
    /// Optional radial clearance per side in mm paired with `nominal_shaft_diameter_mm` (#882).
    #[serde(default)]
    pub radial_clearance_mm: Option<f64>,
    #[serde(default = "default_tol_mm")]
    pub diameter_tol_mm: f64,
    #[serde(default = "default_kind")]
    pub kind: BoreKind,
    /// Optional expected blind depth in mm (evaluated when `kind == blind`).
    #[serde(default)]
    pub depth_mm: Option<f64>,
    #[serde(default)]
    pub depth_tol_mm: Option<f64>,
    /// Least part of the full circle the wall must cover, in degrees; lower it to accept a notch.
    #[serde(default = "default_min_arc_deg")]
    pub min_arc_deg: f64,
    #[serde(default = "default_true")]
    pub required: bool,
}

/// Optional overall bounding-box size requirement in mm.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BboxRequirement {
    pub size_mm: [f64; 3],
    #[serde(default = "default_tol_mm")]
    pub tol_mm: f64,
    #[serde(default = "default_true")]
    pub required: bool,
}

/// Declarative JSON spec contract passed via `--spec` or MCP `print_check`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecContract {
    #[serde(default = "default_units_mm")]
    pub units: String,
    #[serde(default)]
    pub bores: Vec<BoreRequirement>,
    #[serde(default)]
    pub bbox_mm: Option<BboxRequirement>,
}

impl SpecContract {
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let contract: Self =
            serde_json::from_str(raw).map_err(|e| format!("invalid spec JSON: {e}"))?;
        contract.validate()?;
        Ok(contract)
    }

    pub fn from_value(v: &serde_json::Value) -> Result<Self, String> {
        let contract: Self =
            serde_json::from_value(v.clone()).map_err(|e| format!("invalid spec object: {e}"))?;
        contract.validate()?;
        Ok(contract)
    }

    pub fn from_path(path: &Path) -> Result<Self, String> {
        let raw = crate::read_text_file(path, crate::MAX_JSON_BYTES)
            .map_err(|e| format!("failed reading spec '{}': {e}", path.display()))?;
        Self::from_json_str(&raw)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.units.trim().eq_ignore_ascii_case("mm") {
            return Err(format!("spec units must be 'mm' (got '{}')", self.units));
        }
        if self.bores.is_empty() && self.bbox_mm.is_none() {
            return Err("spec must contain at least one bore or bbox_mm requirement".into());
        }
        let mut seen_ids = std::collections::HashSet::new();
        for (idx, b) in self.bores.iter().enumerate() {
            if b.id.trim().is_empty() {
                return Err(format!("spec bore[{idx}] has empty id"));
            }
            if !seen_ids.insert(b.id.clone()) {
                return Err(format!("spec contains duplicate bore id '{}'", b.id));
            }
            let _ = b.axis.to_unit_vec()?;
            if b.center_mm.len() != 2 && b.center_mm.len() != 3 {
                return Err(format!(
                    "spec bore '{}' center_mm must have 2 or 3 coordinates",
                    b.id
                ));
            }
            if b.center_mm.iter().any(|c| !c.is_finite()) {
                return Err(format!("spec bore '{}' center_mm must be finite", b.id));
            }
            if !b.pos_tol_mm.is_finite() || b.pos_tol_mm < 0.0 {
                return Err(format!("spec bore '{}' pos_tol_mm must be >= 0", b.id));
            }
            if !b.diameter_tol_mm.is_finite() || b.diameter_tol_mm < 0.0 {
                return Err(format!("spec bore '{}' diameter_tol_mm must be >= 0", b.id));
            }
            if b.diameter_mm.is_none() && b.nominal_shaft_diameter_mm.is_none() {
                return Err(format!(
                    "spec bore '{}' must set either diameter_mm or nominal_shaft_diameter_mm",
                    b.id
                ));
            }
            if let Some(d) = b.diameter_mm {
                if !d.is_finite() || d <= 0.0 {
                    return Err(format!("spec bore '{}' diameter_mm must be > 0", b.id));
                }
            }
            if let Some(d) = b.nominal_shaft_diameter_mm {
                if !d.is_finite() || d <= 0.0 {
                    return Err(format!(
                        "spec bore '{}' nominal_shaft_diameter_mm must be > 0",
                        b.id
                    ));
                }
            }
            if !(0.0..=360.0).contains(&b.min_arc_deg) {
                return Err(format!("spec bore '{}' min_arc_deg must be 0..360", b.id));
            }
            if let Some(dep) = b.depth_mm {
                if !dep.is_finite() || dep <= 0.0 {
                    return Err(format!("spec bore '{}' depth_mm must be > 0", b.id));
                }
            }
        }
        if let Some(ref bb) = self.bbox_mm {
            if bb.size_mm.iter().any(|v| !v.is_finite() || *v <= 0.0) {
                return Err("spec bbox_mm.size_mm components must be finite and > 0".into());
            }
            if !bb.tol_mm.is_finite() || bb.tol_mm < 0.0 {
                return Err("spec bbox_mm.tol_mm must be finite and >= 0".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureCheckStatus {
    Pass,
    Fail,
    Unchecked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedBoreValues {
    pub axis: [f64; 3],
    pub center_mm: Vec<f64>,
    pub pos_tol_mm: f64,
    pub diameter_mm: f64,
    pub diameter_tol_mm: f64,
    pub kind: BoreKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth_tol_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeasuredBoreValues {
    pub axis: [f64; 3],
    pub center_mm: [f64; 3],
    pub diameter_mm: f64,
    /// Narrowest and widest diameter of the hole, which differ when it is not round.
    pub diameter_range_mm: [f64; 2],
    pub kind: BoreKind,
    pub through: bool,
    pub depth_mm: f64,
    pub arc_deg: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoreErrors {
    pub position_error_mm: f64,
    pub delta_mm: [f64; 3],
    pub diameter_error_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth_error_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureCheckResult {
    pub id: String,
    pub kind: String,
    pub status: FeatureCheckStatus,
    pub required: bool,
    pub units: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<ExpectedBoreValues>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<MeasuredBoreValues>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<BoreErrors>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncheckedFeature {
    pub id: String,
    pub reason: String,
}

/// Complete verification report for a [`SpecContract`] on an exported mesh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpecReport {
    pub passed: bool,
    pub units: String,
    pub checked_count: usize,
    pub passed_count: usize,
    pub failed_count: usize,
    pub unchecked_count: usize,
    pub detected_bore_count: usize,
    pub features: Vec<FeatureCheckResult>,
    pub unchecked: Vec<UncheckedFeature>,
}

/// Context needed to resolve calibrated fit allowances when a bore spec uses nominal shaft + clearance.
#[derive(Debug, Clone, Copy)]
pub struct SpecEvalContext<'a> {
    pub printer_id: &'a str,
    pub nozzle_mm: f64,
    pub material_id: &'a str,
    pub calibration: Option<&'a FitCalibrationProfile>,
}

#[derive(Debug, Clone)]
struct DetectedBore {
    axis: Vec3,
    center: Vec3,
    diameter: f64,
    diameter_range: [f64; 2],
    through: bool,
    /// Partly covered at an end, or closed at both: neither a through nor a blind hole.
    covered: bool,
    depth: f64,
    arc_deg: f64,
}

impl DetectedBore {
    fn kind(&self) -> BoreKind {
        if self.through { BoreKind::Through } else { BoreKind::Blind }
    }
}

/// Gives as many requirements as possible a hole of their own that meets them, those earlier in
/// `order` first. `meeting[r]` lists the holes that meet requirement `r`, best first.
/// Returns the hole of each requirement and the requirement of each hole.
fn match_holes(
    meeting: &[Vec<usize>],
    order: &[usize],
    hole_count: usize,
) -> (Vec<Option<usize>>, Vec<Option<usize>>) {
    let mut hole_of: Vec<Option<usize>> = vec![None; meeting.len()];
    let mut owner: Vec<Option<usize>> = vec![None; hole_count];
    for &start in order {
        // Breadth-first search for a free hole, moving earlier requirements to other holes that
        // meet them. `wanted_by[h]` is the requirement that asked for hole `h`.
        let mut wanted_by: Vec<Option<usize>> = vec![None; hole_count];
        let mut queue = std::collections::VecDeque::from([start]);
        let mut free = None;
        'search: while let Some(r) = queue.pop_front() {
            for &h in &meeting[r] {
                if wanted_by[h].is_some() {
                    continue;
                }
                wanted_by[h] = Some(r);
                match owner[h] {
                    Some(o) => queue.push_back(o),
                    None => {
                        free = Some(h);
                        break 'search;
                    }
                }
            }
        }
        while let Some(h) = free {
            let Some(r) = wanted_by[h] else { break };
            owner[h] = Some(r);
            free = hole_of[r].replace(h);
        }
    }
    (hole_of, owner)
}

/// Build an orthonormal basis `(u, v)` perpendicular to unit `axis`.
fn perp_basis(axis: Vec3) -> (Vec3, Vec3) {
    let ref_v = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = axis.cross(ref_v).normalized();
    let v = axis.cross(u).normalized();
    (u, v)
}

/// Direction `k` of `n` evenly spread across `(u, v)`, turned a little so that rays miss the seams
/// between facets.
fn ring_dir(u: Vec3, v: Vec3, k: u32, n: u32) -> Vec3 {
    let (s, c) = (std::f64::consts::TAU * (f64::from(k) + 0.13) / f64::from(n)).sin_cos();
    u * c + v * s
}

/// What is at one end of a hole's cylindrical wall.
#[derive(Debug, Clone, Copy, PartialEq)]
enum HoleEnd {
    Open,
    /// A floor, reaching this far past the end of the wall.
    Floor(f64),
    /// Something covers part of the end.
    Partly,
}

/// What closes the hole at the end of its cylindrical wall, which lies `half_h` from `center`
/// along `out`.
///
/// Only a floor that starts at the wall's end counts, so geometry further away does not. It is
/// followed inwards while it is one surface: a drill point adds to the depth, a smaller hole
/// through the floor does not.
fn hole_end(bvh: &TriBvh, center: Vec3, out: Vec3, half_h: f64, radius: f64) -> HoleEnd {
    let (u, v) = perp_basis(out);
    let noise = 1e-3 * radius;
    let inside = noise.max(0.01 * half_h);
    // Just off the axis, a ray misses the shared corner of a fan of facets.
    let beside = center + ring_dir(u, v, 0, 8) * (0.05 * radius);
    let blocked = bvh.raycast(beside, out, None).is_some_and(|hit| hit.t < half_h - inside);
    // Where the wall is in each direction, seen from the middle of the hole.
    let mut rings: Vec<(Vec3, f64, f64)> = (0..8)
        .map(|k| ring_dir(u, v, k, 8))
        .filter_map(|dir| {
            let wall = bvh.raycast(center, dir, None).filter(|h| h.t <= 1.1 * radius)?;
            Some((dir, wall.t, 1.02 * wall.t))
        })
        .collect();
    if rings.is_empty() {
        // Two holes drilled towards each other share one wall, and the middle of it lies in the
        // material between them.
        if blocked {
            return HoleEnd::Floor(0.0);
        }
        // A wider hole crosses this one at its middle. Stay clear of the corners of a coarse wall.
        rings = (0..8).map(|k| (ring_dir(u, v, k, 8), 0.93 * radius, 1.02 * radius)).collect();
    }
    // How far past the wall's end the ray at `from` lands, and the slope of the face it meets.
    let probe = |from: Vec3| {
        let hit = bvh.raycast(from, out, None)?;
        let level = hit.normal.dot(out).abs().clamp(1e-3, 1.0);
        Some((hit.t - half_h, (1.0 - level * level).sqrt() / level))
    };
    let walls = rings.len();
    let (mut closed, mut reach) = (0, 0.0_f64);
    // Whether the wall goes on behind the floor all the way round, past the low side of a slope.
    let mut wall_behind = true;
    for (dir, wall_t, side_t) in rings {
        let Some((mut past, mut slope)) = probe(center + dir * (0.98 * wall_t)) else { continue };
        // A floor past the wall's end is joined to it by a chamfer or a curve, which stands in the
        // way sideways too. Between the hole and another part behind it there is a gap.
        let joined = past <= noise
            || bvh
                .raycast(center + out * (half_h + 0.5 * past), dir, None)
                .is_some_and(|side| side.t <= side_t);
        if !joined || past > radius {
            continue;
        }
        closed += 1;
        // The lowest of eight rays is up to a tenth of the radius from the lowest point.
        wall_behind &= past < -(inside + 0.15 * radius * slope);
        reach = reach.max(past);
        let mut at = 0.98;
        for i in (0..=9).rev() {
            let (next_at, step) = (f64::from(i) * 0.1, at - f64::from(i) * 0.1);
            at = next_at;
            let Some((next, next_slope)) = probe(center + dir * (at * wall_t)) else { break };
            // Further than the slope allows is the wall of another hole, or a boss. Half as much
            // again leaves room for a curve, which steepens within a step.
            if (next - past).abs() > 1.5 * step * radius * slope.max(next_slope) + 0.02 * radius {
                break;
            }
            (past, slope) = (next, next_slope);
            reach = reach.max(past);
        }
    }
    // A quarter may miss, where another hole breaks into the floor's edge.
    if 4 * closed >= 3 * walls && !wall_behind {
        HoleEnd::Floor(reach)
    } else if blocked || 4 * closed >= walls {
        HoleEnd::Partly
    } else {
        HoleEnd::Open
    }
}

/// How far a chamfer or a rounded edge carries the mouth past the end of the cylindrical wall at
/// `half_h`, looking along `out`.
fn mouth_reach(bvh: &TriBvh, center: Vec3, out: Vec3, half_h: f64, radius: f64) -> f64 {
    let (u, v) = perp_basis(out);
    let (mut mouth, mut rim) = (half_h, radius);
    // One turn per facet ring of a rounded edge.
    for _ in 0..64 {
        let station = center + out * (mouth + 1e-3 * radius);
        let (mut slopes, mut next, mut dist) = (0, mouth, 0.0_f64);
        for k in 0..8 {
            let Some(hit) = bvh.raycast(station, ring_dir(u, v, k, 8), None) else { continue };
            let tilt = hit.normal.dot(out).abs();
            if !(0.05..0.999).contains(&tilt) || !(0.85 * rim..=1.15 * rim).contains(&hit.t) {
                continue;
            }
            slopes += 1;
            dist = dist.max(hit.t);
            let tri = &bvh.tris()[hit.tri_idx];
            for p in [tri.v0, tri.v1, tri.v2] {
                next = next.max((p - center).dot(out));
                dist = dist.max((p - center - out * (p - center).dot(out)).len());
            }
        }
        if slopes < 6 || next <= mouth + 1e-6 * radius {
            break;
        }
        (mouth, rim) = (next, dist);
    }
    mouth - half_h
}

/// Narrowest and widest diameter of the hole, from the wall facets around it.
///
/// A corner lies on the true outline, but one left where a facet was split lies inside it, and a
/// facet's distance from the axis depends on its width. A hole is narrower than its widest only
/// as far as both say so.
fn diameter_range(bvh: &TriBvh, center: Vec3, axis: Vec3, half_h: f64, radius: f64) -> [f64; 2] {
    let (u, v) = perp_basis(axis);
    let near_wall = 0.05 * radius + 0.02;
    let (mut corner, mut facet) = ([f64::INFINITY, 0.0_f64], [f64::INFINITY, 0.0_f64]);
    let widen = |range: &mut [f64; 2], r: f64| *range = [range[0].min(r), range[1].max(r)];
    for dz in [-0.6 * half_h, 0.0, 0.6 * half_h] {
        for k in 0..16 {
            let Some(hit) = bvh.raycast(center + axis * dz, ring_dir(u, v, k, 16), None) else { continue };
            if hit.normal.dot(axis).abs() > 0.05 {
                continue;
            }
            let tri = &bvh.tris()[hit.tri_idx];
            let radii = [tri.v0, tri.v1, tri.v2].map(|p| {
                let d = p - center;
                (d - axis * d.dot(axis)).len()
            });
            if radii.iter().any(|r| (r - radius).abs() > near_wall) {
                continue;
            }
            for r in radii {
                widen(&mut corner, r);
            }
            widen(&mut facet, (tri.v0 - center).dot(hit.normal).abs());
        }
    }
    if corner[1] == 0.0 {
        return [2.0 * radius; 2];
    }
    let out_of_round = (corner[1] - corner[0]).min(facet[1] - facet[0]);
    [2.0 * (corner[1] - out_of_round), 2.0 * corner[1]]
}

/// Probe a candidate cylindrical bore with active BVH axial & radial rays to determine
/// exact through-vs-blind status, measured depth, and median radial diameter.
fn probe_detected_bore(
    bvh: &TriBvh,
    center: Vec3,
    axis: Vec3,
    est_radius: f64,
    est_height: f64,
    arc_deg: f64,
) -> DetectedBore {
    let ax = axis.normalized();
    let (u, v) = perp_basis(ax);

    // 1. Through or blind, and the depth from the mouth to the deepest point of the floor.
    let half = 0.5 * est_height;
    let ends = [ax, -ax].map(|out| hole_end(bvh, center, out, half, est_radius));
    let through = ends == [HoleEnd::Open; 2];
    let covered = !ends.contains(&HoleEnd::Open) || ends.contains(&HoleEnd::Partly);
    let depth = est_height
        + match ends {
            [HoleEnd::Floor(floor), HoleEnd::Open] => floor + mouth_reach(bvh, center, -ax, half, est_radius),
            [HoleEnd::Open, HoleEnd::Floor(floor)] => floor + mouth_reach(bvh, center, ax, half, est_radius),
            _ => 0.0,
        };

    let median = |vals: &mut Vec<f64>| -> f64 {
        vals.sort_by(|a, b| a.total_cmp(b));
        vals[vals.len() / 2]
    };

    // 2. Median-of-3-station radial ring probe to cross-check bore diameter immune to tessellation seams.
    let mut radial_samples = Vec::new();
    let probe_max = est_radius * 1.5 + 1.0;
    let half_h = (est_height * 0.3).min(depth * 0.3);
    for &dz in &[-half_h, 0.0, half_h] {
        let station = center + ax * dz;
        for k in 0..16 {
            if let Some(hit) = bvh.raycast(station, ring_dir(u, v, k, 16), None) {
                if hit.t >= 1e-4
                    && hit.t <= probe_max
                    && (hit.t - est_radius).abs() <= est_radius * 0.25 + 0.2
                {
                    radial_samples.push(hit.t);
                }
            }
        }
    }
    let measured_diameter = if radial_samples.len() >= 8 {
        // Use the fitted feature diameter when radial samples agree closely (fitted circle avoids
        // polygonal apothem bias on coarse 24-32-segment STL holes); otherwise report radial median.
        let med_d = 2.0 * median(&mut radial_samples);
        let fit_d = 2.0 * est_radius;
        if (med_d - fit_d).abs() <= fit_d * 0.05 + 0.05 {
            fit_d
        } else {
            med_d
        }
    } else {
        2.0 * est_radius
    };

    DetectedBore {
        axis: ax,
        center,
        diameter: measured_diameter,
        diameter_range: diameter_range(bvh, center, ax, half, est_radius),
        through,
        covered,
        depth,
        arc_deg,
    }
}

/// Evaluate a [`SpecContract`] against a mm-scaled [`PolyMesh`] in the mesh's exact coordinate frame (#881, #882).
pub fn verify_spec_on_mesh(
    mesh: &PolyMesh,
    contract: &SpecContract,
    ctx: Option<SpecEvalContext<'_>>,
) -> SpecReport {
    let mut results = Vec::new();
    let mut unchecked = Vec::new();

    if mesh.verts.is_empty() || mesh.faces.is_empty() {
        for b in &contract.bores {
            let reason = "mesh is empty; bore could not be measured".to_string();
            unchecked.push(UncheckedFeature {
                id: b.id.clone(),
                reason: reason.clone(),
            });
            results.push(FeatureCheckResult {
                id: b.id.clone(),
                kind: "bore".into(),
                status: FeatureCheckStatus::Unchecked,
                required: b.required,
                units: "mm".into(),
                expected: None,
                measured: None,
                errors: None,
                fit: None,
                reason: Some(reason),
            });
        }
        return SpecReport {
            passed: false,
            units: "mm".into(),
            checked_count: 0,
            passed_count: 0,
            failed_count: 0,
            unchecked_count: unchecked.len(),
            detected_bore_count: 0,
            features: results,
            unchecked,
        };
    }

    // Optional bbox_mm check.
    if let Some(ref bb_req) = contract.bbox_mm {
        let sz = mesh.aabb().size().to_array();
        let err = [
            sz[0] - bb_req.size_mm[0],
            sz[1] - bb_req.size_mm[1],
            sz[2] - bb_req.size_mm[2],
        ];
        let max_err = err.iter().map(|e| e.abs()).fold(0.0_f64, f64::max);
        let ok = max_err <= bb_req.tol_mm + 1e-9;
        results.push(FeatureCheckResult {
            id: "bbox_mm".into(),
            kind: "bbox".into(),
            status: if ok {
                FeatureCheckStatus::Pass
            } else {
                FeatureCheckStatus::Fail
            },
            required: bb_req.required,
            units: "mm".into(),
            expected: None,
            measured: None,
            errors: Some(BoreErrors {
                position_error_mm: max_err,
                delta_mm: err,
                diameter_error_mm: 0.0,
                depth_error_mm: None,
            }),
            fit: None,
            reason: if ok {
                None
            } else {
                Some(format!(
                    "bbox size [{:.3}, {:.3}, {:.3}] mm deviates by {:.4} mm from [{:.3}, {:.3}, {:.3}] ±{:.3} mm",
                    sz[0], sz[1], sz[2], max_err, bb_req.size_mm[0], bb_req.size_mm[1], bb_req.size_mm[2], bb_req.tol_mm
                ))
            },
        });
    }

    // Extract cylindrical bores from the mesh (works on raw STL / OBJ / 3MF / GLB / Sculta).
    let features = extract_all_features(mesh);
    let bvh = TriBvh::build(mesh);
    let detected: Vec<DetectedBore> = features
        .cylinders
        .iter()
        .filter(|c| c.kind == "bore")
        .map(|c| {
            probe_detected_bore(
                &bvh,
                Vec3::from_array(c.center),
                Vec3::from_array(c.axis),
                c.radius,
                c.height,
                c.arc_deg,
            )
        })
        .collect();

    // Precompute perpendicular center error between requirement `b` and detected bore `d`.
    let perp_delta = |req_ax: Vec3, req_center: &[f64], det_center: Vec3| -> (Vec3, f64) {
        if req_center.len() == 2 {
            // Interpret [u, v] as the two axes perpendicular to canonical X/Y/Z axis.
            let target = if req_ax.z.abs() >= 0.99 {
                Vec3::new(req_center[0], req_center[1], det_center.z)
            } else if req_ax.x.abs() >= 0.99 {
                Vec3::new(det_center.x, req_center[0], req_center[1])
            } else if req_ax.y.abs() >= 0.99 {
                Vec3::new(req_center[0], det_center.y, req_center[1])
            } else {
                let (u, v) = perp_basis(req_ax);
                u * req_center[0] + v * req_center[1] + req_ax * det_center.dot(req_ax)
            };
            let diff = det_center - target;
            let perp = diff - req_ax * diff.dot(req_ax);
            (perp, perp.len())
        } else {
            let target = Vec3::new(req_center[0], req_center[1], req_center[2]);
            let diff = det_center - target;
            let perp = diff - req_ax * diff.dot(req_ax);
            (perp, perp.len())
        }
    };

    struct ResolvedReq {
        axis: Vec3,
        expected_diameter: f64,
        fit: Option<FitResolution>,
        unchecked_reason: Option<String>,
    }

    let mut resolved_reqs = Vec::with_capacity(contract.bores.len());
    for req in &contract.bores {
        let axis = match req.axis.to_unit_vec() {
            Ok(a) => a,
            Err(e) => {
                resolved_reqs.push(ResolvedReq {
                    axis: Vec3::Z,
                    expected_diameter: req.diameter_mm.unwrap_or(0.0),
                    fit: None,
                    unchecked_reason: Some(e),
                });
                continue;
            }
        };
        let mut fit_res = None;
        let expected_diameter = if let Some(shaft_d) = req.nominal_shaft_diameter_mm {
            let radial_clr = req.radial_clearance_mm.unwrap_or(0.0);
            let orient = BoreOrientation::from_axis(axis);
            let (pid, noz, mid, cal) = match ctx {
                Some(c) => (c.printer_id, c.nozzle_mm, c.material_id, c.calibration),
                None => ("unknown", 0.4, "unknown", None),
            };
            match resolve_bore_fit(cal, pid, noz, mid, orient, shaft_d, radial_clr) {
                Ok(fr) => {
                    let target_d = req.diameter_mm.unwrap_or(fr.compensated_cutter_diameter_mm);
                    fit_res = Some(fr);
                    target_d
                }
                Err(e) => {
                    resolved_reqs.push(ResolvedReq {
                        axis,
                        expected_diameter: 0.0,
                        fit: None,
                        unchecked_reason: Some(e),
                    });
                    continue;
                }
            }
        } else {
            req.diameter_mm.unwrap_or(0.0)
        };
        resolved_reqs.push(ResolvedReq {
            axis,
            expected_diameter,
            fit: fit_res,
            unchecked_reason: None,
        });
    }

    // Every way `det` misses `req`; empty when it meets it.
    let bore_failures = |req: &BoreRequirement, r: &ResolvedReq, det: &DetectedBore| -> Vec<String> {
        let (delta_vec, pos_err) = perp_delta(r.axis, &req.center_mm, det.center);
        let diam_err = det.diameter - r.expected_diameter;
        let measured_kind = det.kind();
        let depth_err = req.depth_mm.map(|exp_d| det.depth - exp_d);
        let mut fail_reasons = Vec::new();
        let tilt_deg = det.axis.dot(r.axis).abs().min(1.0).acos().to_degrees();
        if tilt_deg > AXIS_TOL_DEG {
            fail_reasons.push(format!("axis is tilted by {tilt_deg:.2} deg, more than {AXIS_TOL_DEG} deg"));
        }
        if det.arc_deg < req.min_arc_deg {
            fail_reasons.push(format!(
                "wall covers {:.0} deg of the circle, less than {:.0} deg",
                det.arc_deg, req.min_arc_deg
            ));
        }
        if pos_err > req.pos_tol_mm + 1e-9 {
            fail_reasons.push(format!(
                "center offset {:.4} mm (delta [{:.4}, {:.4}, {:.4}] mm) exceeds ±{:.4} mm",
                pos_err, delta_vec.x, delta_vec.y, delta_vec.z, req.pos_tol_mm
            ));
        }
        if diam_err.abs() > req.diameter_tol_mm + 1e-9 {
            fail_reasons.push(format!(
                "diameter {:.4} mm deviates by {:+.4} mm from {:.4} ±{:.4} mm",
                det.diameter, diam_err, r.expected_diameter, req.diameter_tol_mm
            ));
        }
        if det.covered {
            fail_reasons.push("hole is partly covered at an end, or closed at both".into());
        } else if measured_kind != req.kind {
            fail_reasons.push(format!(
                "bore is {} (depth {:.3} mm), expected {}",
                measured_kind.as_str(),
                det.depth,
                req.kind.as_str()
            ));
        }
        if req.kind == BoreKind::Blind {
            if let (Some(exp_depth), Some(d_err)) = (req.depth_mm, depth_err) {
                let dtol = req.depth_tol_mm.unwrap_or(req.diameter_tol_mm);
                if d_err.abs() > dtol + 1e-9 {
                    fail_reasons.push(format!(
                        "blind depth {:.4} mm deviates by {:+.4} mm from {:.4} ±{:.4} mm",
                        det.depth, d_err, exp_depth, dtol
                    ));
                }
            }
        }
        // Reported apart from the diameter, which is right on average for an oval.
        let [narrow, wide] = det.diameter_range;
        let off = (wide - r.expected_diameter).max(r.expected_diameter - narrow);
        if diam_err.abs() <= req.diameter_tol_mm + 1e-9
            && off > req.diameter_tol_mm + 1e-9
        {
            fail_reasons.push(format!(
                "hole is not round: {narrow:.4} to {wide:.4} mm across, expected {:.4} ±{:.4} mm",
                r.expected_diameter, req.diameter_tol_mm
            ));
        }
        fail_reasons
    };

    // How far hole `di` is from what requirement `ri` asks: position to the micrometre, then the
    // diameter error, which decides between holes on one axis.
    let distance = |ri: usize, di: usize| {
        let (r, det) = (&resolved_reqs[ri], &detected[di]);
        let (_, pos_err) = perp_delta(r.axis, &contract.bores[ri].center_mm, det.center);
        ((pos_err * 1e3).round(), (det.diameter - r.expected_diameter).abs(), pos_err)
    };
    let closer = |a: &(f64, f64, f64), b: &(f64, f64, f64)| {
        a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)).then_with(|| a.2.total_cmp(&b.2))
    };
    let checkable = |ri: usize| resolved_reqs[ri].unchecked_reason.is_none();
    let meeting: Vec<Vec<usize>> = (0..contract.bores.len())
        .map(|ri| {
            let mut holes: Vec<usize> = (0..detected.len())
                .filter(|&di| {
                    let req = &contract.bores[ri];
                    // Most holes are ruled out by position or size, without wording why.
                    let (_, diam_err, pos_err) = distance(ri, di);
                    checkable(ri)
                        && pos_err <= req.pos_tol_mm + 1e-9
                        && diam_err <= req.diameter_tol_mm + 1e-9
                        && bore_failures(req, &resolved_reqs[ri], &detected[di]).is_empty()
                })
                .collect();
            holes.sort_by(|&a, &b| closer(&distance(ri, a), &distance(ri, b)));
            holes
        })
        .collect();
    let mut order: Vec<usize> = (0..contract.bores.len()).collect();
    order.sort_by_key(|&ri| !contract.bores[ri].required);
    let (mut req_match, mut owner) = match_holes(&meeting, &order, detected.len());
    // Requirements nothing meets take the holes left, closest pair first, to report what is wrong.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for &ri in order.iter().filter(|&&ri| req_match[ri].is_none() && checkable(ri)) {
        let parallel = |di: &usize| detected[*di].axis.dot(resolved_reqs[ri].axis).abs() >= 0.99;
        pairs.extend((0..detected.len()).filter(|&di| owner[di].is_none()).filter(parallel).map(|di| (ri, di)));
    }
    pairs.sort_by(|&(ra, da), &(rb, db)| closer(&distance(ra, da), &distance(rb, db)));
    for (ri, di) in pairs {
        if req_match[ri].is_none() && owner[di].is_none() {
            owner[di] = Some(ri);
            req_match[ri] = Some(di);
        }
    }

    for (ri, req) in contract.bores.iter().enumerate() {
        let r = &resolved_reqs[ri];
        if let Some(ref reason) = r.unchecked_reason {
            unchecked.push(UncheckedFeature {
                id: req.id.clone(),
                reason: reason.clone(),
            });
            results.push(FeatureCheckResult {
                id: req.id.clone(),
                kind: "bore".into(),
                status: FeatureCheckStatus::Unchecked,
                required: req.required,
                units: "mm".into(),
                expected: None,
                measured: None,
                errors: None,
                fit: r.fit.clone(),
                reason: Some(reason.clone()),
            });
            continue;
        }

        let expected = ExpectedBoreValues {
            axis: r.axis.to_array(),
            center_mm: req.center_mm.clone(),
            pos_tol_mm: req.pos_tol_mm,
            diameter_mm: r.expected_diameter,
            diameter_tol_mm: req.diameter_tol_mm,
            kind: req.kind,
            depth_mm: req.depth_mm,
            depth_tol_mm: req.depth_tol_mm,
        };

        let Some(di) = req_match[ri] else {
            let reason = format!(
                "no unmatched bore parallel to [{:.2}, {:.2}, {:.2}] found (detected {} total bore(s))",
                r.axis.x,
                r.axis.y,
                r.axis.z,
                detected.len()
            );
            results.push(FeatureCheckResult {
                id: req.id.clone(),
                kind: "bore".into(),
                status: FeatureCheckStatus::Fail,
                required: req.required,
                units: "mm".into(),
                expected: Some(expected),
                measured: None,
                errors: None,
                fit: r.fit.clone(),
                reason: Some(reason),
            });
            continue;
        };

        let det = &detected[di];
        let (delta_vec, pos_err) = perp_delta(r.axis, &req.center_mm, det.center);
        let diam_err = det.diameter - r.expected_diameter;
        let measured_kind = det.kind();
        let depth_err = req.depth_mm.map(|exp_d| det.depth - exp_d);

        let fail_reasons = bore_failures(req, r, det);

        let status = if fail_reasons.is_empty() {
            FeatureCheckStatus::Pass
        } else {
            FeatureCheckStatus::Fail
        };

        results.push(FeatureCheckResult {
            id: req.id.clone(),
            kind: "bore".into(),
            status,
            required: req.required,
            units: "mm".into(),
            expected: Some(expected),
            measured: Some(MeasuredBoreValues {
                axis: det.axis.to_array(),
                center_mm: det.center.to_array(),
                diameter_mm: det.diameter,
                diameter_range_mm: det.diameter_range,
                kind: measured_kind,
                through: det.through,
                depth_mm: det.depth,
                arc_deg: det.arc_deg,
            }),
            errors: Some(BoreErrors {
                position_error_mm: pos_err,
                delta_mm: delta_vec.to_array(),
                diameter_error_mm: diam_err,
                depth_error_mm: depth_err,
            }),
            fit: r.fit.clone(),
            reason: if fail_reasons.is_empty() {
                None
            } else {
                Some(fail_reasons.join("; "))
            },
        });
    }

    let passed_count = results
        .iter()
        .filter(|r| r.status == FeatureCheckStatus::Pass)
        .count();
    let failed_count = results
        .iter()
        .filter(|r| r.status == FeatureCheckStatus::Fail)
        .count();
    let unchecked_count = results
        .iter()
        .filter(|r| r.status == FeatureCheckStatus::Unchecked)
        .count();
    let checked_count = passed_count + failed_count;
    let passed = !results
        .iter()
        .any(|r| r.required && r.status != FeatureCheckStatus::Pass);

    SpecReport {
        passed,
        units: "mm".into(),
        checked_count,
        passed_count,
        failed_count,
        unchecked_count,
        detected_bore_count: detected.len(),
        features: results,
        unchecked,
    }
}
