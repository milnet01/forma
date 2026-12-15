//! Compare against analytic box volumes at face, edge and corner contacts,
//! including small gaps, thin intersections and nearly aligned diagonals.
use sculta_core::boolean::{
    boolean_op, check_overlapping_components, check_self_intersections, BoolOp, OverlapCheck,
    SELF_INTERSECTION_BUDGET,
};
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::primitives::make_box;
use sculta_core::Material;

#[test]
fn near_contact_retains_box_volume_and_topology() {
    for scale in [0.001_f64, 1.0, 1000.0] {
        let a = make_box(2.0 * scale, 2.0 * scale, 2.0 * scale, 1);
        for half in [0.5_f64, 1.0] {
            for (x, y, z) in [
                (1.5, 1.5, 1.5),
                (1.5, 1.5, 0.0),
                (1.5, 0.0, 0.0),
                (2.0, 0.0, 0.0),
                (1.0, 1.0, 1.0),
                (0.0, 0.0, 0.0),
                (0.5, 0.5, 0.5),
                (1.0, 0.0, 0.0),
            ] {
                for dx in [0.0, 1e-9, -1e-9, 1e-6, -1e-6] {
                    let size = 2.0 * half * scale;
                    let mut b = make_box(size, size, size, 2);
                    b.translate(Vec3::new(x + dx, y, z) * scale);
                    // Compute in units of scale so the oracle has no absolute size threshold.
                    let width = |p: f64| ((p + half).min(1.0) - (p - half).max(-1.0)).max(0.0);
                    let overlap = width(x + dx) * width(y) * width(z);
                    for (op, expected) in [
                        (BoolOp::Union, 8.0 + (2.0 * half).powi(3) - overlap),
                        (BoolOp::Difference, 8.0 - overlap),
                        (BoolOp::Intersect, overlap),
                    ] {
                        let case =
                            format!("{op:?} scale={scale} half={half} at=({x},{y},{z}) dx={dx}");
                        let mesh = boolean_op(&a, &b, op, None, 3).expect("box boolean");
                        assert_eq!(mesh.faces.is_empty(), expected == 0.0, "{case}");
                        if expected == 0.0 {
                            continue;
                        }
                        let inv = MeshInvariants::compute(&mesh);
                        let actual = inv.signed_volume / scale.powi(3);
                        assert!(
                            (expected - actual).abs() <= 8e-12,
                            "{case}: {actual} vs {expected}"
                        );
                        assert!(inv.watertight && inv.consistent_winding, "{case}");
                        assert_eq!(
                            check_overlapping_components(&mesh),
                            OverlapCheck::Clear,
                            "{case}"
                        );
                        assert_eq!(
                            check_self_intersections(&mesh, SELF_INTERSECTION_BUDGET),
                            OverlapCheck::Clear,
                            "{case}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn cutting_faces_retain_material_tags_and_reversed_planes() {
    let a = make_box(2.0, 2.0, 2.0, 1);
    let mut b = make_box(1.0, 1.0, 1.0, 2);
    b.translate(Vec3::new(0.0, 1.499999, 0.0));
    let material = Material {
        name: "tool".into(),
        ..Default::default()
    };
    b.assign_material(material.clone(), None);
    let cut = boolean_op(&a, &b, BoolOp::Difference, Some("slot"), 9).unwrap();
    let mut tool_faces = 0;
    for f in &cut.faces {
        let sr = f.surface.expect("analytic plane");
        assert!((sr.id as usize) < cut.surfaces.len());
        if f.has_tag("bool:slot") {
            tool_faces += 1;
            assert_eq!(f.op_id, 9);
            assert_eq!(cut.materials[f.mat_id as usize], material);
            assert!(!sr.same_sense);
            assert!(sr.id as usize >= a.surfaces.len());
        } else {
            assert_eq!(f.op_id, 1);
            assert!(sr.same_sense);
        }
    }
    assert_eq!(tool_faces, 5);
}

#[test]
fn a_sheared_box_keeps_its_shape() {
    let mut skew = make_box(2.0, 2.0, 2.0, 1);
    for v in &mut skew.verts {
        v.x += 0.25 * v.z;
    }
    skew.clear_surfaces();
    let enclosing = make_box(4.0, 4.0, 4.0, 2);
    let inside = boolean_op(&skew, &enclosing, BoolOp::Intersect, None, 3).unwrap();
    // Shearing preserves volume 8, but the bounding box has volume 10.
    assert!((inside.signed_volume() - 8.0).abs() < 1e-9);
}
