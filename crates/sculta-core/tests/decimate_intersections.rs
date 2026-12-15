use sculta_core::boolean::{check_self_intersections, OverlapCheck, SELF_INTERSECTION_BUDGET};
use sculta_core::math::Vec3;
use sculta_core::mesh::{Material, PolyMesh};
use sculta_core::ops::decimate_mesh;
use sculta_core::primitives::{make_pipe, make_sphere, make_torus};
use sculta_core::Scene;

fn strict_decimation(mesh: PolyMesh) -> PolyMesh {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    assert_eq!(
        check_self_intersections(&mesh, SELF_INTERSECTION_BUDGET),
        OverlapCheck::Clear
    );
    let before = scene.set_part("part", mesh).expect("valid test solid");
    let source = scene.get_part("part").expect("source");
    let out = decimate_mesh(source, 0.25, None, 2).expect("decimate");
    assert!(out.self_intersection_certified());
    // Recheck the geometry without the certificate that set_part will reuse.
    let mut geometry = PolyMesh::new();
    geometry.append_mesh(&out);
    assert!(!geometry.self_intersection_certified());
    assert_eq!(
        check_self_intersections(&geometry, SELF_INTERSECTION_BUDGET),
        OverlapCheck::Clear
    );
    let after = scene
        .set_part("part", out.clone())
        .expect("valid decimated solid");
    assert!(
        after.tris <= before.tris * 9 / 10,
        "{} -> {}",
        before.tris,
        after.tris
    );
    assert!(after.watertight && after.signed_volume > 0.0);
    assert_eq!(after.non_manifold_edges, 0);
    assert_eq!(after.components, before.components);
    out
}

#[test]
fn thin_pipe_preserves_its_bore() {
    let mut pipe = make_pipe(1.0, 0.99, 1.0, 64, 1).expect("pipe");
    pipe.smooth_angle_deg = Some(29.0);
    pipe.weighted_normals = false;
    let lining = Material {
        name: "lining".into(),
        ..Material::default()
    };
    pipe.assign_material(lining, Some("bore"));
    let bore_id = pipe
        .faces
        .iter()
        .find(|f| f.has_tag("bore"))
        .expect("bore")
        .mat_id;
    let out = strict_decimation(pipe);
    assert_eq!(out.smooth_angle_deg, Some(29.0));
    assert!(!out.weighted_normals);
    assert_eq!(out.materials[bore_id as usize].name, "lining");
    assert!(out.faces.iter().any(|f| f.has_tag("bore")));
    assert!(out
        .faces
        .iter()
        .all(|f| f.has_tag("bore") == (f.mat_id == bore_id)));
}

#[test]
fn tall_pipe_with_twenty_thousand_triangles_stays_clear() {
    // make_pipe caps its segment count. Build the four rings at full resolution.
    const SEGMENTS: usize = 2500;
    let mut pipe = PolyMesh::new();
    let mut rings = Vec::with_capacity(SEGMENTS);
    for i in 0..SEGMENTS {
        let angle = std::f64::consts::TAU * i as f64 / SEGMENTS as f64;
        let (s, c) = angle.sin_cos();
        rings.push(
            [(1.0, -5.0), (1.0, 5.0), (0.99, 5.0), (0.99, -5.0)]
                .map(|(r, z)| pipe.add_vert(Vec3::new(r * c, r * s, z))),
        );
    }
    for i in 0..SEGMENTS {
        let a = rings[i];
        let b = rings[(i + 1) % SEGMENTS];
        for k in 0..4 {
            let next = (k + 1) % 4;
            pipe.add_face([a[k], b[k], b[next], a[next]], 1, None);
        }
    }
    // The tilted full-height walls span multiple X cells and all Z cells,
    // exercising coarse storage and large queries alongside the fine rim faces.
    pipe.rotate_deg(0.0, 2.0, 0.0);
    assert_eq!(pipe.faces.len() * 2, 20_000);
    strict_decimation(pipe);
}

#[test]
fn concentric_spheres_preserve_the_cavity() {
    // A chord created on the outer shell can cut through the finer inner surface.
    let mut outer = make_sphere(1.0, 32, 16, 1);
    let mut inner = make_sphere(0.995, 32, 16, 1);
    inner.flip_winding();
    outer.append_mesh(&inner);
    let out = strict_decimation(outer.clone());
    let again = decimate_mesh(&outer, 0.25, None, 2).expect("repeat decimation");
    assert_eq!(out.geometry_fingerprint(), again.geometry_fingerprint());
}

#[test]
fn closely_spaced_rings_keep_separate_surfaces() {
    // Three independent solids separated radially by only 0.004 units.
    let mut rings = make_torus(1.0, 0.12, 64, 16, 1);
    for radius in [1.244, 1.488] {
        rings.append_mesh(&make_torus(radius, 0.12, 64, 16, 1));
    }
    rings.translate(Vec3::new(1200.0, -600.0, 75.0));
    strict_decimation(rings);
}

#[test]
fn intersecting_input_still_decimates() {
    let mut mesh = make_sphere(1.0, 16, 8, 1);
    let mut other = mesh.clone();
    other.translate(Vec3::new(0.83, 0.12, 0.04));
    mesh.append_mesh(&other);
    assert_eq!(
        check_self_intersections(&mesh, SELF_INTERSECTION_BUDGET),
        OverlapCheck::Overlap
    );
    let out = decimate_mesh(&mesh, 1.0, Some(100), 2).expect("non-strict decimation");
    assert_eq!(out.faces.len(), 100);
}
