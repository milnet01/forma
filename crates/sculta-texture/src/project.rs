//! UV projection after modelling ends (spec §4.3 `project`).
//!
//! Coordinates are model units divided by `tile`, with `v` up as in the spec's formulas.
//! Core's glTF export writes `1 - v`, because glTF puts `v = 0` at the top of a picture,
//! so pictures stay upright on walls. Spans, and so real-world scale (INV-4), are unchanged.

use crate::texset::{Axis, MaterialTex, Projection};
use sculta_core::math::Vec3;
use sculta_core::PolyMesh;
use std::collections::BTreeMap;
use std::f64::consts::PI;

/// Per material: faces projected, and how many of them had zero area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectionStats {
    pub faces: usize,
    pub degenerate: usize,
}

/// Write UVs to the faces of every textured material in `mesh`.
///
/// Returns `None` when no face of the mesh uses a textured material, so the caller can keep
/// sharing the original mesh. Stats are added into `stats`, keyed by material name.
pub fn project_mesh(
    mesh: &PolyMesh,
    set: &BTreeMap<String, MaterialTex>,
    stats: &mut BTreeMap<String, ProjectionStats>,
) -> Result<Option<PolyMesh>, String> {
    let rules: Vec<Option<&MaterialTex>> =
        mesh.materials.iter().map(|m| set.get(&m.name)).collect();
    let rule_of = |mat_id: u16| rules.get(mat_id as usize).copied().flatten();
    if !mesh.faces.iter().any(|f| rule_of(f.mat_id).is_some()) {
        return Ok(None);
    }
    let bb = mesh.aabb();
    let center = bb.center();
    let diag = bb.size().len();
    let min_area = (diag * diag * 1e-14).max(f64::MIN_POSITIVE);

    let mut out = mesh.clone();
    for fi in 0..out.faces.len() {
        let Some(rule) = rule_of(out.faces[fi].mat_id) else {
            continue;
        };
        let name = &mesh.materials[out.faces[fi].mat_id as usize].name;
        let st = stats.entry(name.clone()).or_default();
        st.faces += 1;
        let corners: Vec<Vec3> = out.faces[fi].verts.iter().map(|&v| mesh.verts[v]).collect();
        let n = mesh.face_normal(fi);
        let degenerate = mesh.face_area(fi) <= min_area || n.len_sq() < 0.5;
        let uvs = match rule.project {
            Projection::Keep => {
                let f = &out.faces[fi];
                if f.uvs.len() != f.verts.len() {
                    return Err(format!(
                        "material '{name}' uses project \"keep\" but some of its faces have no UVs; make unwrap() the last op of the part"
                    ));
                }
                continue;
            }
            _ if degenerate => {
                st.degenerate += 1;
                vec![[0.0, 0.0]; corners.len()]
            }
            Projection::Box => corners.iter().map(|&p| box_uv(p, n, rule.tile)).collect(),
            Projection::Cylinder => cylinder_uvs(&corners, n, center, rule.axis, rule.tile),
        };
        out.faces[fi].uvs = uvs;
    }
    Ok(Some(out))
}

/// Each face takes the axis nearest its normal (Z wins ties, as core's triplanar UVs do).
fn box_uv(p: Vec3, n: Vec3, tile: f64) -> [f32; 2] {
    let q = p / tile;
    let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
    let (u, v) = if az >= ax && az >= ay {
        // Spec §4.3 leaves ±Z unsigned, so a bottom face shows the picture mirrored.
        (q.x, q.y)
    } else if ax >= ay {
        (q.y * n.x.signum(), q.z)
    } else {
        (-q.x * n.y.signum(), q.z)
    };
    [u as f32, v as f32]
}

/// Basis `(e1, e2, axis)` for the cylinder axis, right-handed.
fn axis_basis(axis: Axis) -> (Vec3, Vec3, Vec3) {
    let x = Vec3::new(1.0, 0.0, 0.0);
    let y = Vec3::new(0.0, 1.0, 0.0);
    let z = Vec3::new(0.0, 0.0, 1.0);
    match axis {
        Axis::X => (y, z, x),
        Axis::Y => (z, x, y),
        Axis::Z => (x, y, z),
    }
}

/// u = angle × distance from the axis; v = height. Caps (normal within 45° of the axis) are
/// projected flat as `box` would. A face across the ±π seam gets continuous u values.
fn cylinder_uvs(corners: &[Vec3], n: Vec3, center: Vec3, axis: Axis, tile: f64) -> Vec<[f32; 2]> {
    let (e1, e2, a) = axis_basis(axis);
    if n.dot(a).abs() > std::f64::consts::FRAC_1_SQRT_2 {
        return corners.iter().map(|&p| box_uv(p, n, tile)).collect();
    }
    let polar: Vec<(f64, f64, f64)> = corners
        .iter()
        .map(|&p| {
            let d = p - center;
            let (r1, r2) = (d.dot(e1), d.dot(e2));
            (r2.atan2(r1), r1.hypot(r2), d.dot(a))
        })
        .collect();
    let lo = polar.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
    let hi = polar.iter().map(|c| c.0).fold(f64::NEG_INFINITY, f64::max);
    let wraps = hi - lo > PI;
    polar
        .iter()
        .map(|&(theta, dist, h)| {
            let theta = if wraps && theta < 0.0 {
                theta + 2.0 * PI
            } else {
                theta
            };
            [(theta * dist / tile) as f32, (h / tile) as f32]
        })
        .collect()
}
