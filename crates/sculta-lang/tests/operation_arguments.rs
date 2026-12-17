use sculta_core::ops::{bevel_edges, decimate_mesh};
use sculta_core::primitives::make_box;
use sculta_core::{EdgeSelector, Scene};
use sculta_lang::{eval_script, Dialect};

#[test]
fn invalid_mesh_arguments_report_the_parameter() {
    for (op, needle) in [
        ("bevel(all, -0.1)", "bevel: width"),
        ("bevel(all, width=0)", "bevel: width"),
        ("remesh(-1)", "remesh: voxel_size"),
        ("remesh(size=-1)", "remesh: voxel_size"),
        ("decimate(2)", "decimate: ratio"),
        ("lod(ratio=1.001)", "decimate: ratio"),
    ] {
        let script = format!("p = box(1,1,1) | {op}");
        let err = eval_script(&mut Scene::new(), Dialect::Pipe, &script).unwrap_err();
        assert!(err.contains(needle), "{op}: {err}");
    }
}

#[test]
fn mesh_arguments_allow_auto_sizing_and_valid_decimation_targets() {
    for op in [
        "remesh(0)",
        "decimate(1)",
        "decimate(0.01)",
        "decimate(faces=6)",
    ] {
        let script = format!("p = box(1,1,1) | {op}");
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let obs = eval_script(&mut scene, Dialect::Pipe, &script).unwrap();
        assert!(obs.ok, "{op}: {}", obs.text);
    }
}

#[test]
fn bevel_and_decimate_reject_non_finite_arguments_at_the_core_boundary() {
    let mesh = make_box(1.0, 1.0, 1.0, 1);
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(bevel_edges(&mesh, &EdgeSelector::All, value, 1, 2).is_err());
        assert!(decimate_mesh(&mesh, value, None, 2).is_err());
    }
}

#[test]
fn named_mesh_list_warns_that_it_is_not_a_part() {
    // #774, #777: a mesh list bound to a plain name makes no part, so say so.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, "posts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]").unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("'posts' holds a list of meshes") && w.contains("posts = union([...])"), "{w}");
    assert!(!w.contains("still in the scene"), "no earlier part to mention: {w}");

    // An earlier part under the same name is still exported; the warning says so.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, "posts = box(4, 5, 6)\nposts = [box(1, 1, 1), box(1, 1, 1, at=(3, 0, 0))]").unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("the earlier part 'posts' is still in the scene"), "{w}");

    // After del() there is no earlier part to mention; a flattened list is a part, so no warning.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, "posts = box(4, 5, 6)\ndel(\"posts\")\nposts = [box(1, 1, 1), box(1, 1, 1, at=(3, 0, 0))]\nb = [box(1, 1, 1), box(1, 1, 1, at=(3, 0, 0))] | flat()").unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("'posts' holds a list of meshes") && !w.contains("still in the scene"), "{w}");
    assert!(!w.contains("'b' holds"), "{w}");

    // Helpers and number lists stay silent.
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        "_posts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]\nxs = [1, 2]\nplate = box(5, 1, 0.2) | add(_posts)",
    )
    .unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}
