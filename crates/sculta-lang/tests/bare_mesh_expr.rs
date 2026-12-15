//! #367: standalone mesh expressions must not silently discard geometry after a part exists.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn single_standalone_mesh_still_saves_as_result() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, "box(4, 2, 0.4) | cut(cyl(0.5, 1))").unwrap();
    assert!(obs.ok, "{}", obs.text);
    assert_eq!(s.part_names(), vec!["result"]);
}

#[test]
fn bare_pipe_after_named_part_errors_and_rolls_back() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, "plate = box(4, 2, 0.4)").unwrap();
    let before_faces = s.get_part("plate").unwrap().faces.len();

    let err = eval_script(
        &mut s,
        Dialect::Pipe,
        "plate = box(4, 2, 0.4)\nplate | cut(cyl(0.5, 1))",
    )
    .unwrap_err();
    assert!(err.contains("line 2:"), "expected line 2 in error: {err}");
    assert!(
        err.contains("plate = plate | cut(...)"),
        "expected pipe assignment fix in error: {err}"
    );
    assert_eq!(s.part_names(), vec!["plate"]);
    assert_eq!(s.get_part("plate").unwrap().faces.len(), before_faces);

    // Chained multi-pipe expression must keep later operations in its prefix suggestion.
    let err_chained = eval_script(
        &mut s,
        Dialect::Pipe,
        "plate | cut(cyl(0.5, 1)) | move(1, 0, 0)",
    )
    .unwrap_err();
    assert!(err_chained.contains("line 1:"), "err={err_chained}");
    assert!(
        err_chained.contains("prefix the statement with 'plate = '"),
        "expected prefix hint in error: {err_chained}"
    );
    assert!(
        err_chained.contains("plate = plate | cut(...) | ..."),
        "expected chained pipe hint in error: {err_chained}"
    );

    // Also when evaluated as a follow-up turn against an already-populated scene.
    let err_followup = eval_script(&mut s, Dialect::Pipe, "box(1, 1, 1)").unwrap_err();
    assert!(err_followup.contains("line 1:"), "err={err_followup}");
    assert!(err_followup.contains("name = ..."), "err={err_followup}");
    assert_eq!(s.part_names(), vec!["plate"]);
    assert_eq!(s.get_part("plate").unwrap().faces.len(), before_faces);

    // Bare local `_tmp` mesh variable (not registered in scene) still errors.
    let err_local = eval_script(&mut s, Dialect::Pipe, "_tmp = box(1, 1, 1)\n_tmp").unwrap_err();
    assert!(err_local.contains("line 2:"), "err={err_local}");
    assert_eq!(s.part_names(), vec!["plate"]);
    assert_eq!(s.get_part("plate").unwrap().faces.len(), before_faces);
}

#[test]
fn bare_mesh_list_errors_on_empty_and_populated_scenes() {
    let mut empty = Scene::new();
    empty.strict_manifold = true;
    let err_empty = eval_script(&mut empty, Dialect::Pipe, "[box(1, 1, 1)]").unwrap_err();
    assert!(
        err_empty.contains("line 1:"),
        "expected line 1 in error: {err_empty}"
    );
    assert!(
        err_empty.contains("union([...])"),
        "expected union hint in error: {err_empty}"
    );
    assert!(empty.part_names().is_empty());

    let mut s = Scene::new();
    s.strict_manifold = true;
    let err = eval_script(
        &mut s,
        Dialect::Pipe,
        "plate = box(4, 2, 0.4)\n[box(1, 1, 1)]",
    )
    .unwrap_err();
    assert!(err.contains("line 2:"), "expected line 2 in error: {err}");
    assert!(
        err.contains("union([...])"),
        "expected union hint in error: {err}"
    );
    assert!(
        s.part_names().is_empty(),
        "transactional eval must roll back: {:?}",
        s.part_names()
    );
}

#[test]
fn valid_bare_directives_and_queries_after_named_part_succeed() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
units("mm")
plate = box(40, 20, 4) | cut(cyl(5, 10))
other = box(10, 10, 4, at=(50, 0, 0))
section(plate, 0)
clearance(plate, other)
features(plate)
smooth(35)
plate
1 + 2
# trailing comment
"#,
    )
    .unwrap();
    assert!(obs.ok, "{}", obs.text);
    assert_eq!(s.part_names(), vec!["other", "plate"]);
    assert_eq!(s.unit, sculta_core::Unit::Millimeter);
    assert_eq!(s.export_settings.smooth_deg, Some(35.0));
}
