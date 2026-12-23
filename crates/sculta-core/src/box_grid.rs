//! Axis-aligned box topology helpers including solid edge frames (#889).

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;

/// Closed solid frame along the 12 edges of an axis-aligned box with per-quad source panel index.
#[derive(Debug, Clone)]
pub struct BoxFrame {
    /// Watertight 40-vertex, 48-quad frame mesh.
    pub mesh: PolyMesh,
    /// Original input face index (`0..6`) that generated each quad in `mesh.faces`.
    pub source_faces: Vec<usize>,
}

/// Build a closed solid frame along all twelve edges of an axis-aligned rectangular box (#889).
///
/// The input must be an axis-aligned rectangular box with 8 corner vertices and 6 outward-oriented
/// quad faces (in any face order and vertex rotation). Each directed edge of each panel produces
/// an outer and inner quad (`8` quads per panel, `48` quads and `40` vertices total), with
/// corner ridge vertices lying along the body diagonal at `±width / 2` from each box corner.
pub fn box_frame(mesh: &PolyMesh, width: f64, op_id: u32) -> Result<BoxFrame, String> {
    if !width.is_finite() || width <= 0.0 {
        return Err("box_frame: width must be finite and positive".into());
    }
    if mesh.verts.len() != 8 || mesh.faces.len() != 6 {
        return Err(format!(
            "box_frame: expected an 8-vertex, 6-face axis-aligned box (got V={}, F={})",
            mesh.verts.len(),
            mesh.faces.len()
        ));
    }

    let bb = mesh.aabb();
    let sz = bb.size();
    let min_side = sz.x.min(sz.y).min(sz.z);
    if !sz.is_finite() || min_side <= 1e-12 {
        return Err("box_frame: degenerate box extents".into());
    }
    if width >= min_side - 1e-12 {
        return Err(format!(
            "box_frame: width ({width}) must be strictly smaller than shortest side ({min_side})"
        ));
    }
    let tol = (sz.len() * 1e-7).max(1e-10);

    // Map each input vertex to its unique box corner bitmask (bit 0 = +X, bit 1 = +Y, bit 2 = +Z).
    let mut vert_corner = [0usize; 8];
    let mut corner_seen = [false; 8];
    for (vi, &p) in mesh.verts.iter().enumerate() {
        let bx = if (p.x - bb.min.x).abs() <= tol {
            0
        } else if (p.x - bb.max.x).abs() <= tol {
            1
        } else {
            return Err("box_frame: vertex does not lie on axis-aligned box corners".into());
        };
        let by = if (p.y - bb.min.y).abs() <= tol {
            0
        } else if (p.y - bb.max.y).abs() <= tol {
            2
        } else {
            return Err("box_frame: vertex does not lie on axis-aligned box corners".into());
        };
        let bz = if (p.z - bb.min.z).abs() <= tol {
            0
        } else if (p.z - bb.max.z).abs() <= tol {
            4
        } else {
            return Err("box_frame: vertex does not lie on axis-aligned box corners".into());
        };
        let mask = bx | by | bz;
        if corner_seen[mask] {
            return Err("box_frame: duplicate box corner vertex".into());
        }
        corner_seen[mask] = true;
        vert_corner[vi] = mask;
    }

    // Validate all 6 faces are distinct axis-aligned outward quads.
    let mut panel_seen = [false; 6];
    let mut panel_normals = [Vec3::ZERO; 6];
    let center = bb.center();
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.verts.len() != 4 {
            return Err(format!("box_frame: face {fi} is not a quad"));
        }
        let masks = [
            vert_corner[f.verts[0]],
            vert_corner[f.verts[1]],
            vert_corner[f.verts[2]],
            vert_corner[f.verts[3]],
        ];
        // Identify the constant axis shared by all 4 corners of this panel.
        let all_and = masks[0] & masks[1] & masks[2] & masks[3];
        let all_or = masks[0] | masks[1] | masks[2] | masks[3];
        let mut axis_hit = None;
        for bit_idx in 0..3 {
            let bit = 1usize << bit_idx;
            if (all_and & bit) != 0 {
                axis_hit = Some((bit_idx * 2 + 1, bit_idx, 1.0));
                break;
            }
            if (all_or & bit) == 0 {
                axis_hit = Some((bit_idx * 2, bit_idx, -1.0));
                break;
            }
        }
        let Some((panel_id, axis_idx, sign)) = axis_hit else {
            return Err(format!("box_frame: face {fi} is not aligned with a box face"));
        };
        if panel_seen[panel_id] {
            return Err("box_frame: duplicate box panel".into());
        }
        panel_seen[panel_id] = true;

        let expected_n = match axis_idx {
            0 => Vec3::new(sign, 0.0, 0.0),
            1 => Vec3::new(0.0, sign, 0.0),
            _ => Vec3::new(0.0, 0.0, sign),
        };
        let fnrm = mesh.face_normal(fi);
        if fnrm.len_sq() <= 1e-12 || fnrm.normalized().dot(expected_n) < 1.0 - 1e-6 {
            return Err(format!(
                "box_frame: face {fi} is not an outward-oriented box panel"
            ));
        }
        // Ensure vertices walk the perimeter (adjacent corners differ by exactly 1 bit).
        for k in 0..4 {
            if (masks[k] ^ masks[(k + 1) % 4]).count_ones() != 1 {
                return Err(format!("box_frame: face {fi} has non-perimeter corner order"));
            }
        }
        let fcenter = (mesh.verts[f.verts[0]]
            + mesh.verts[f.verts[1]]
            + mesh.verts[f.verts[2]]
            + mesh.verts[f.verts[3]])
            * 0.25;
        if (fcenter - center).dot(expected_n) <= 0.0 {
            return Err(format!("box_frame: face {fi} faces inward"));
        }
        panel_normals[fi] = expected_n;
    }

    let half = width * 0.5;
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();

    // 16 corner ridge vertices: 8 outer + 8 inner on the body diagonal ±half from each corner.
    let mut outer_corner_vid = [0usize; 8];
    let mut inner_corner_vid = [0usize; 8];
    for mask in 0..8usize {
        let sx = if (mask & 1) != 0 { 1.0 } else { -1.0 };
        let sy = if (mask & 2) != 0 { 1.0 } else { -1.0 };
        let sz_s = if (mask & 4) != 0 { 1.0 } else { -1.0 };
        let corner = Vec3::new(
            if (mask & 1) != 0 { bb.max.x } else { bb.min.x },
            if (mask & 2) != 0 { bb.max.y } else { bb.min.y },
            if (mask & 4) != 0 { bb.max.z } else { bb.min.z },
        );
        let diag = Vec3::new(sx, sy, sz_s);
        outer_corner_vid[mask] = out.add_vert(corner + diag * half);
        inner_corner_vid[mask] = out.add_vert(corner - diag * half);
    }

    // For each source panel, add 4 inset opening vertices (24 total -> 16 + 24 = 40 vertices)
    // and emit 2 quads (outer + inner) per directed edge (8 quads per panel -> 48 quads).
    let mut source_faces = Vec::with_capacity(48);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = panel_normals[fi];
        let mut open_vids = [0usize; 4];
        let mut masks = [0usize; 4];
        for k in 0..4 {
            let vi = f.verts[k];
            let mask = vert_corner[vi];
            masks[k] = mask;
            let diag = Vec3::new(
                if (mask & 1) != 0 { 1.0 } else { -1.0 },
                if (mask & 2) != 0 { 1.0 } else { -1.0 },
                if (mask & 4) != 0 { 1.0 } else { -1.0 },
            );
            let tangent_out = diag - n * diag.dot(n);
            open_vids[k] = out.add_vert(mesh.verts[vi] - tangent_out * half);
        }
        for k in 0..4 {
            let kn = (k + 1) % 4;
            let m0 = masks[k];
            let m1 = masks[kn];
            let r_out0 = outer_corner_vid[m0];
            let r_out1 = outer_corner_vid[m1];
            let r_in0 = inner_corner_vid[m0];
            let r_in1 = inner_corner_vid[m1];
            let o0 = open_vids[k];
            let o1 = open_vids[kn];

            let fo = out.add_face(SmallVec::from_slice(&[r_out0, r_out1, o1, o0]), op_id, None);
            out.faces[fo].mat_id = f.mat_id;
            source_faces.push(fi);

            let fi_in = out.add_face(SmallVec::from_slice(&[o0, o1, r_in1, r_in0]), op_id, None);
            out.faces[fi_in].mat_id = f.mat_id;
            source_faces.push(fi);
        }
    }

    Ok(BoxFrame {
        mesh: out,
        source_faces,
    })
}
