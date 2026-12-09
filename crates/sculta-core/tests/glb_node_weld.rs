use sculta_core::export::write_scene_glb_bytes;
use sculta_core::import::read_glb_bytes;
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::primitives::make_box;
use std::sync::Arc;

#[test]
fn single_mesh_glb_import_preserves_separate_shells_across_touching_nodes() {
    let a = Arc::new(make_box(1.0, 1.0, 1.0, 1));
    let mut b_mesh = make_box(1.0, 1.0, 1.0, 2);
    b_mesh.translate(Vec3::new(1.0, 0.0, 0.0));
    let b = Arc::new(b_mesh);
    let glb = write_scene_glb_bytes(&[("a", &a, [0.0; 3]), ("b", &b, [0.0; 3])], true)
        .expect("export scene glb");

    let imported = read_glb_bytes(&glb).expect("import single mesh glb");
    let inv = MeshInvariants::compute(&imported);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 2, "touching GLB nodes must stay 2 separate closed shells: {inv:?}");
    assert!((inv.volume - 2.0).abs() < 1e-6);
}
