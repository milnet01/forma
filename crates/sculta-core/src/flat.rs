//! Flat one-sided shapes for game assets: a card (one rectangle) and a filled 2D outline.
//!
//! Both lie in the XY plane at z = 0, face +Z and carry UVs, so a picture shows without
//! `unwrap()`. They are open surfaces, not solids: see [`PolyMesh::open_surface`].

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::sketch2d::{extrude_loops_2d, Pt2};

/// The part of a picture a shape shows, measured from its top-left corner as glTF does:
/// `[left, top, right, bottom]`. The whole picture is `[0.0, 0.0, 1.0, 1.0]`.
pub type UvRect = [f64; 4];

pub const FULL_UV: UvRect = [0.0, 0.0, 1.0, 1.0];

/// A `w` by `h` rectangle centred on the origin. The top of the picture is at +Y.
pub fn make_card(w: f64, h: f64, uv: UvRect, op_id: u32) -> Result<PolyMesh, String> {
    if !w.is_finite() || !h.is_finite() || w <= 1e-9 || h <= 1e-9 {
        return Err(format!("card width and height must be positive (got w={w}, h={h})"));
    }
    let (x, y) = (w * 0.5, h * 0.5);
    let mut mesh = PolyMesh::new();
    let corners = [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(x, y)| mesh.add_vert(Vec3::new(x, y, 0.0)));
    mesh.add_face(corners, op_id, Some("card"));
    finish_flat(mesh, uv)
}

/// A filled outline with optional holes. `uv` spans the outline's bounding box.
pub fn make_poly2d(loops: &[Vec<Pt2>], holes: &[Vec<Pt2>], uv: UvRect, op_id: u32) -> Result<PolyMesh, String> {
    // The top cap of an extrusion is this shape, with its hole and outline checks already done.
    let mut mesh = extrude_loops_2d(loops, holes, 0.0, 1.0, op_id).map_err(|e| e.replace("extrude2d", "poly2d"))?;
    let verts = std::mem::take(&mut mesh.verts);
    mesh.faces.retain(|f| f.verts.iter().all(|&v| verts[v].z > 0.5));
    mesh.verts = verts.into_iter().map(|v| Vec3::new(v.x, v.y, 0.0)).collect();
    mesh.clear_surfaces();
    mesh.compact_unused_verts();
    for f in &mut mesh.faces {
        f.tags.clear();
        f.add_tag("poly2d");
    }
    finish_flat(mesh, uv)
}

/// Where `normals()` points the shading normals of a flat shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NormalMode {
    /// Straight up (+Z), so grass is lit like the ground under it.
    Up,
    /// Away from a centre, the middle of the bounding box by default, so a bush is lit like a ball.
    Out(Option<Vec3>),
}

/// Set the shading normal of every corner of a flat shape.
pub fn set_normals(mesh: &mut PolyMesh, mode: NormalMode) -> Result<(), String> {
    if !mesh.is_open_surface() {
        return Err("normals() sets the lighting of flat shapes made with card() or poly2d(); use smooth() or flat() on a solid".into());
    }
    let centre = match mode {
        NormalMode::Up => None,
        NormalMode::Out(at) => {
            let bb = mesh.aabb();
            Some(at.unwrap_or((bb.min + bb.max) * 0.5))
        }
    };
    for f in &mut mesh.faces {
        f.normals = f
            .verts
            .iter()
            .map(|&v| match centre.map(|c| mesh.verts[v] - c) {
                // A corner on the centre itself has no outward direction.
                Some(d) if d.len_sq() > 1e-18 => d.normalized(),
                _ => Vec3::Z,
            })
            .collect();
    }
    Ok(())
}

fn finish_flat(mut mesh: PolyMesh, [left, top, right, bottom]: UvRect) -> Result<PolyMesh, String> {
    let usable = |a: f64, b: f64| a.is_finite() && b.is_finite() && a != b;
    if !usable(left, right) || !usable(top, bottom) {
        return Err(format!(
            "uv must be (left, top, right, bottom) with left != right and top != bottom (got {left}, {top}, {right}, {bottom})"
        ));
    }
    let bb = mesh.aabb();
    let size = bb.size();
    for f in &mut mesh.faces {
        f.uvs = f
            .verts
            .iter()
            .map(|&v| {
                let p = mesh.verts[v];
                let across = (p.x - bb.min.x) / size.x;
                let down = (bb.max.y - p.y) / size.y;
                // A face's own v grows upwards; the exporters turn it round where the format needs it.
                [(left + (right - left) * across) as f32, (1.0 - (top + (bottom - top) * down)) as f32]
            })
            .collect();
    }
    mesh.open_surface = true;
    Ok(mesh)
}
