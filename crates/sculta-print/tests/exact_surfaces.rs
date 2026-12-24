use sculta_print::{default_material_for_printer, get_printer, load_sculta_script, DfmOptions};
use sculta_print::{units::scale_scene_to_mm, LoadedGeometry, LoadedInput};

/// The radius of every cylinder surface that the STEP export of `input` writes.
fn step_cylinder_radii(input: &LoadedInput) -> Vec<f64> {
    let printer = get_printer("bambu_p1s").expect("printer");
    let bytes = input
        .export_to_format_bytes("step", printer, default_material_for_printer(printer), &Default::default())
        .expect("STEP export");
    String::from_utf8(bytes)
        .expect("STEP text")
        .lines()
        .filter(|l| l.contains("CYLINDRICAL_SURFACE"))
        .map(|l| l.rsplit(',').next().expect("a last field").trim_end_matches(");").trim().parse().expect("radius"))
        .collect()
}

#[test]
fn scaling_a_scene_keeps_its_cylinders() {
    let mut input = load_sculta_script(
        "units(\"m\")\na = cyl(0.01,0.02,segs=32)\nb = cyl(0.01,0.02,segs=32,at=(0.05,0,0))",
        "two",
    )
    .expect("script");
    let LoadedGeometry::Scene(scene) = &input.geometry else { panic!("expected a scene") };
    input.geometry = LoadedGeometry::Scene(scale_scene_to_mm(scene, 1000.0));
    let radii = step_cylinder_radii(&input);
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!(radii.iter().all(|r| (r - 10.0).abs() < 1e-6), "{radii:?}");
}

#[test]
fn auto_orienting_keeps_cylinders() {
    let printer = get_printer("bambu_p1s").expect("printer");
    let material = default_material_for_printer(printer);
    for (script, count) in [
        ("a = cyl(10,40,segs=32) | rot(0,90,0)", 1),
        ("a = cyl(10,40,segs=32) | rot(0,90,0)\nb = cyl(10,40,segs=32,at=(0,30,0)) | rot(0,90,0)", 2),
    ] {
        let input = load_sculta_script(&format!("units(\"mm\")\n{script}"), "part").expect("script");
        let (oriented, result) = input
            .auto_orient_mm(printer, material, &DfmOptions::default())
            .expect("orient");
        assert!(result.rotated_from_input, "the lying cylinder should be stood up");
        assert_eq!(step_cylinder_radii(&oriented).len(), count, "{script}");
    }
}

#[test]
fn auto_orienting_one_mesh_turns_its_surface_and_normals() {
    use sculta_core::{math::Vec3, primitives::make_cylinder, AnalyticSurface};
    let printer = get_printer("bambu_p1s").expect("printer");
    let mut lying = make_cylinder(10.0, 40.0, 32, 1);
    let normals: Vec<Vec3> = (0..lying.faces.len()).map(|fi| lying.face_normal(fi)).collect();
    for (face, n) in lying.faces.iter_mut().zip(normals) {
        face.normals = vec![n; face.verts.len()];
    }
    lying.rotate_deg(0.0, 90.0, 0.0);
    let turned = sculta_print::auto_orient(&lying, printer, default_material_for_printer(printer), &DfmOptions::default())
        .expect("orient")
        .mesh;
    let axis = turned.surfaces.iter().find_map(|s| match s {
        AnalyticSurface::Cylinder { axis, .. } => Some(*axis),
        _ => None,
    });
    assert!(axis.expect("a cylinder").z.abs() > 0.999_999, "the cylinder should stand: {axis:?}");
    for (fi, face) in turned.faces.iter().enumerate() {
        assert!(face.normals[0].dot(turned.face_normal(fi)) > 0.999, "face {fi} kept its old normal");
    }
}
