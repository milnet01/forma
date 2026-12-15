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
