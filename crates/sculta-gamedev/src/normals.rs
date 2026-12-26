//! Exact pre-triangulation **Face-Weighted Normals (FWN)** for mid-poly hard-surface CAD assets.
//!
//! Made famous by *Star Citizen*, *Alien: Isolation*, and *Sunset Overdrive*: instead of baking
//! unique normal maps to hide low-poly shading gradients, Sculta's exact CAD bevels (`bevel("all", r)`)
//! combine with area-weighted vertex normals computed directly on un-triangulated `PolyMesh` n-gons
//! *before* triangulation.
//!
//! Why Sculta has an unfair advantage over mesh-only post-processors:
//! - Sculta's `PolyMesh` retains exact un-triangulated n-gon face areas (`A_f`), so large planar
//!   panels are never fragmented into uneven triangles before weighting.
//! - Sculta faces carry semantic CAD tags (`"bevel"`, `"chamfer"`, `"fillet"`, `"top"`, `"side"`),
//!   allowing bevel strips to smoothly bridge adjacent 90° flat panels while large flat panels
//!   stay >99.5% optically planar (zero pillowy shading gradients!).

use sculta_core::math::Vec3;
use sculta_core::PolyMesh;

/// Default exponent `p` in `weight = area^p * corner_angle * tag_factor`.
/// `p = 2.0` gives crisp planar panels with smooth specular highlights along CAD chamfers.
pub const DEFAULT_FWN_POWER: f64 = 2.0;

/// Default crease threshold (degrees) for smooth normal grouping across adjacent faces.
pub const DEFAULT_FWN_SMOOTH_DEG: f64 = 65.0;

/// Returns true if a Sculta `PolyMesh` face carries a bevel/chamfer/fillet semantic tag.
#[inline]
fn is_bevel_tagged(tags: &[sculta_core::Tag]) -> bool {
    tags.iter().any(|t| {
        let low = t.to_ascii_lowercase();
        low.contains("bevel") || low.contains("chamfer") || low.contains("fillet")
    })
}

/// Exact area of a (possibly n-gon) polygon face in 3D via fan cross-product magnitude.
fn polygon_area_and_normal(mesh: &PolyMesh, fi: usize) -> (f64, Vec3) {
    let f = &mesh.faces[fi];
    if f.verts.len() < 3 {
        return (0.0, Vec3::Z);
    }
    let p0 = mesh.verts[f.verts[0]];
    let mut sum = Vec3::ZERO;
    for k in 1..(f.verts.len() - 1) {
        let e1 = mesh.verts[f.verts[k]] - p0;
        let e2 = mesh.verts[f.verts[k + 1]] - p0;
        sum += e1.cross(e2);
    }
    let twice_area = sum.len();
    if twice_area <= 1e-18 {
        (0.0, mesh.face_normal(fi))
    } else {
        (0.5 * twice_area, sum * (1.0 / twice_area))
    }
}

/// Interior corner angle (radians) at vertex index `ci` of face `fi`.
fn corner_angle(mesh: &PolyMesh, fi: usize, ci: usize) -> f64 {
    let verts = &mesh.faces[fi].verts;
    let n = verts.len();
    if n < 3 {
        return 1.0;
    }
    let prev = mesh.verts[verts[(ci + n - 1) % n]];
    let curr = mesh.verts[verts[ci]];
    let next = mesh.verts[verts[(ci + 1) % n]];
    let a = (prev - curr).normalized();
    let b = (next - curr).normalized();
    if a.len_sq() < 1e-16 || b.len_sq() < 1e-16 {
        return 1.0;
    }
    a.dot(b).clamp(-1.0, 1.0).acos().max(1e-4)
}

/// Compute exact pre-triangulation Face-Weighted Normals (`[face_idx][corner_idx]`) on a `PolyMesh`.
///
/// - `area_power`: area exponent `p` (clamped to `0.5..=6.0`, default `2.0`). Higher values keep
///   large planar faces even flatter next to chamfers.
/// - `smooth_angle_deg`: crease angle threshold in degrees (`5.0..=180.0`, default `65.0`).
///   Edges sharper than this remain hard creases unless bridged by a `bevel`/`chamfer`/`fillet` face.
#[must_use]
pub fn compute_face_weighted_normals(
    mesh: &PolyMesh,
    area_power: f64,
    smooth_angle_deg: f64,
) -> Vec<Vec<Vec3>> {
    let n_faces = mesh.faces.len();
    let n_verts = mesh.verts.len();
    if n_faces == 0 || n_verts == 0 {
        return Vec::new();
    }

    let power = if area_power.is_finite() {
        area_power.clamp(0.5, 6.0)
    } else {
        DEFAULT_FWN_POWER
    };
    let smooth_deg = if smooth_angle_deg.is_finite() {
        smooth_angle_deg.clamp(5.0, 180.0)
    } else {
        DEFAULT_FWN_SMOOTH_DEG
    };
    let cos_thresh = smooth_deg.to_radians().cos();

    // 1. Precompute exact n-gon area, unit normal, bevel classification, and vertex->face adjacency
    let mut face_areas = vec![0.0_f64; n_faces];
    let mut face_normals = vec![Vec3::Z; n_faces];
    let mut face_is_bevel = vec![false; n_faces];
    let mut vert_faces: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n_verts];

    for (fi, f) in mesh.faces.iter().enumerate() {
        let (area, norm) = polygon_area_and_normal(mesh, fi);
        face_areas[fi] = area.max(1e-12);
        face_normals[fi] = norm;
        face_is_bevel[fi] = is_bevel_tagged(&f.tags);
        for (ci, &vi) in f.verts.iter().enumerate() {
            if vi < n_verts {
                vert_faces[vi].push((fi, ci));
            }
        }
    }

    // Normalize areas by mean face area so `area.powf(power)` never underflows/overflows on tiny/huge scales
    let mean_area = (face_areas.iter().sum::<f64>() / n_faces as f64).max(1e-12);
    let mut face_weights = vec![1.0_f64; n_faces];
    for fi in 0..n_faces {
        let norm_area = (face_areas[fi] / mean_area).clamp(1e-6, 1e6);
        let tag_factor = if face_is_bevel[fi] { 0.12 } else { 1.0 };
        face_weights[fi] = norm_area.powf(power) * tag_factor;
    }

    // 2. Accumulate area-weighted smooth normals per face corner
    let mut out = Vec::with_capacity(n_faces);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n_self = face_normals[fi];
        let self_bevel = face_is_bevel[fi];
        let mut corners = Vec::with_capacity(f.verts.len());

        for (ci, &vi) in f.verts.iter().enumerate() {
            let mut accum = n_self * (face_weights[fi] * corner_angle(mesh, fi, ci));
            if vi < n_verts {
                for &(fj, cj) in &vert_faces[vi] {
                    if fj == fi {
                        continue;
                    }
                    let n_other = face_normals[fj];
                    let dot = n_self.dot(n_other);
                    let other_bevel = face_is_bevel[fj];
                    // Smooth across faces within crease angle, or gently across bevel transitions
                    // (bevel faces typically sit at ~45 deg to planar panels, dot ~= 0.707)
                    let min_dot = if self_bevel || other_bevel {
                        cos_thresh.min(0.45)
                    } else {
                        cos_thresh
                    };
                    if dot >= min_dot {
                        let ang = corner_angle(mesh, fj, cj);
                        accum += n_other * (face_weights[fj] * ang);
                    }
                }
            }
            let final_n = if accum.len_sq() > 1e-18 {
                accum.normalized()
            } else {
                n_self
            };
            corners.push(final_n);
        }
        out.push(corners);
    }

    out
}
