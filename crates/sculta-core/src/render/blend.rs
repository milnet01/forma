//! Depth keys for translucent faces. GLB splits a polygon into independent triangles,
//! so a face ID alone cannot keep its pieces together in the painter's order.

use crate::invariants::dsu_find;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

pub(super) struct BlendFace {
    face: usize,
    pub group: usize,
    weight: f64,
}

/// Only edge-connected triangles can join. Distinct parts that merely occupy the
/// same plane must still compete for depth independently.
pub(super) fn prepare(mesh: &PolyMesh, normals: &[Vec3], faces: &[usize]) -> Vec<BlendFace> {
    let mut edges = Vec::new();
    for (slot, &fi) in faces.iter().enumerate() {
        let [a, b, c] = *mesh.faces[fi].verts.as_slice() else {
            continue;
        };
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edges.push(((u.min(v), u.max(v)), slot as u32, u < v));
        }
    }
    edges.sort_unstable_by_key(|e| e.0);
    let mut parent: Vec<u32> = (0..faces.len() as u32).collect();
    for run in edges.chunk_by(|a, b| a.0 == b.0) {
        let &[(_, a, forward), (_, b, reverse)] = run else {
            continue;
        };
        if forward == reverse {
            continue;
        }
        let i = faces[a as usize];
        let j = faces[b as usize];
        // Sharing an edge fixes the plane offset. Allow for f32 position rounding
        // on import, but keep creases and material boundaries separate.
        if mesh.faces[i].mat_id != mesh.faces[j].mat_id
            || (normals[i] - normals[j]).len_sq() > 1e-10
        {
            continue;
        }
        let a = dsu_find(&mut parent, a);
        let b = dsu_find(&mut parent, b);
        // The first submitted face breaks ties, even for interleaved triangles.
        parent[a.max(b) as usize] = a.min(b);
    }

    let mut total_area = vec![0.; faces.len()];
    let mut result = Vec::with_capacity(faces.len());
    for (slot, &face) in faces.iter().enumerate() {
        let group = dsu_find(&mut parent, slot as u32) as usize;
        let weight = if mesh.faces[face].verts.len() == 3 {
            mesh.face_area(face)
        } else {
            1.0
        };
        total_area[group] += weight;
        result.push(BlendFace {
            face,
            group,
            weight,
        });
    }
    for (slot, item) in result.iter_mut().enumerate() {
        // Weight by area so subdividing a triangle does not shift the patch's depth.
        if total_area[item.group] > 0.0 {
            item.weight /= total_area[item.group];
        } else {
            item.weight = 1.0;
            item.group = slot;
        }
    }
    result
}

pub(super) fn depths(mesh: &PolyMesh, faces: &[BlendFace], projected: &[[f32; 3]]) -> Vec<f64> {
    let mut depths = vec![0.; faces.len()];
    for item in faces {
        let verts = &mesh.faces[item.face].verts;
        let sum = verts
            .iter()
            .map(|&v| f64::from(projected[v][2]))
            .sum::<f64>();
        depths[item.group] += item.weight * (sum / verts.len() as f64);
    }
    depths
}

#[cfg(test)]
mod tests {
    use super::*;
    use smallvec::smallvec;

    #[test]
    fn patch_order_respects_connectivity_material_and_creases() {
        let mut mesh = PolyMesh::new();
        mesh.verts = vec![
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec3::X + Vec3::Y,
            Vec3::X * 2.,
            Vec3::Z,
        ];
        mesh.add_face(smallvec![0, 1, 2], 0, None);
        mesh.add_face(smallvec![1, 4, 3], 0, None);
        mesh.add_face(smallvec![2, 1, 3], 0, None);
        mesh.add_face(smallvec![1, 0, 5], 0, None);
        let normals: Vec<_> = (0..4).map(|i| mesh.face_normal(i)).collect();
        let groups = |m: &PolyMesh, faces: &[usize]| {
            prepare(m, &normals, faces)
                .iter()
                .map(|f| f.group)
                .collect::<Vec<_>>()
        };
        // Face 2 connects the coplanar faces 0 and 1. Face 3 folds down at the edge.
        assert_eq!(groups(&mesh, &[0, 1, 2, 3]), [0, 0, 0, 3]);
        assert_eq!(groups(&mesh, &[0, 1]), [0, 1]);
        mesh.faces[1].mat_id = 1;
        assert_eq!(groups(&mesh, &[0, 1, 2, 3]), [0, 1, 0, 3]);
    }
}
