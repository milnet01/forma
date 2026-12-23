//! Whole-scene limits: stored faces, instance count, and faces unpacked from shared instances.

use sculta_core::instancing::Trs;
use sculta_core::invariants::LintOptions;
use sculta_core::math::Vec3;
use sculta_core::primitives::make_box;
use sculta_core::{PolyMesh, Scene};

/// A box has 6 faces.
fn cube() -> PolyMesh {
    make_box(1.0, 1.0, 1.0, 1)
}

fn row(n: usize, step: f64) -> Vec<Trs> {
    (0..n)
        .map(|i| Trs::from_translation(Vec3::new(i as f64 * step, 0.0, 0.0)))
        .collect()
}

fn scene_with_face_cap(cap: usize) -> Scene {
    let mut s = Scene::new();
    s.max_total_faces = cap;
    s
}

#[test]
fn parts_stop_at_the_scene_face_budget() {
    let mut s = scene_with_face_cap(12);
    s.set_part("a", cube()).expect("6 of 12");
    s.set_part("b", cube()).expect("12 of 12");
    let err = s.set_part("c", cube()).unwrap_err().to_string();
    assert!(err.contains("18 faces, exceeding safety budget (12)"), "{err}");
    assert_eq!(s.part_names(), ["a", "b"]);
    // Replacing a part frees its old faces first.
    s.set_part("b", cube()).expect("replacement");
    s.remove_part("a").expect("remove");
    s.set_part("c", cube()).expect("room again");
    // Over a lowered budget, a part may be replaced by one no larger, but not grow.
    s.max_total_faces = 6;
    s.set_part("c", cube()).expect("no growth");
    let mut bigger = cube();
    bigger.append_mesh(&cube());
    assert!(s.set_part("c", bigger).is_err());
}

#[test]
fn an_instance_prototype_counts_once_towards_stored_faces() {
    let mut s = scene_with_face_cap(12);
    s.add_instances("peg", cube(), row(100, 3.0), None)
        .expect("copies share one prototype");
    s.add_instances("peg", cube(), row(50, 3.0), None)
        .expect("replacing a set");
    s.set_part("a", cube()).expect("12 of 12");
    let err = s
        .add_instances("nut", cube(), row(1, 3.0), None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("18 faces, exceeding safety budget (12)"), "{err}");
}

#[test]
fn instance_count_is_capped_over_all_sets() {
    let mut s = Scene::new();
    s.max_total_instances = 4;
    let err = s
        .add_instances("a", cube(), row(5, 3.0), None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("5 instances, exceeding safety budget (4)"), "{err}");
    s.add_instances("a", cube(), row(3, 3.0), None).expect("3 of 4");
    assert!(s.add_instances("b", cube(), row(2, 3.0), None).is_err());
    s.add_instances("a", cube(), row(4, 3.0), None)
        .expect("a replaced set does not count twice");
}

#[test]
fn unpacking_instances_is_capped_but_glb_keeps_sharing() {
    let mut s = scene_with_face_cap(30);
    s.add_instances("peg", cube(), row(6, 3.0), None).expect("6 stored");
    for ext in [
        "obj", "3mf", "stl", "ply", "off", "usda", "usdz", "dae", "amf", "x3d", "wrl", "vox", "dxf",
        "step", "png", "svg",
    ] {
        let err = s.export_scene_bytes(ext).unwrap_err().to_string();
        assert!(err.contains("36 faces, exceeding safety budget (30)"), "{ext}: {err}");
    }
    s.export_scene_bytes("glb").expect("glb shares the prototype");
    s.max_total_faces = 36;
    s.export_scene_bytes("obj").expect("exactly at the budget");
    s.max_total_faces = 0;
    s.export_scene_bytes("stl").expect("0 turns the check off");
}

#[test]
fn lint_stops_unpacking_instances_at_the_budget() {
    let overlapping = |cap| {
        let mut s = scene_with_face_cap(cap);
        s.add_instances("peg", cube(), row(6, 0.5), None).expect("instances");
        let report = s.lint(LintOptions::default());
        report
            .findings
            .into_iter()
            .find(|f| f.code == "CONTACT_CHECK_INCOMPLETE")
            .map(|f| f.message)
    };
    assert_eq!(overlapping(36), None);
    let msg = overlapping(18).expect("incomplete");
    assert!(msg.contains("face budget (18)"), "{msg}");

    // Past the pair limit as well: one finding, whose total counts every candidate pair.
    let mut s = scene_with_face_cap(60);
    s.add_instances("peg", cube(), row(100, 0.001), None).expect("instances");
    let report = s.lint(LintOptions::default());
    let msgs: Vec<&str> = report
        .findings
        .iter()
        .filter(|f| f.code == "CONTACT_CHECK_INCOMPLETE")
        .map(|f| f.message.as_str())
        .collect();
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    assert!(msgs[0].contains("of 4950 candidate pairs"), "{msgs:?}");
}

#[test]
fn a_mapped_scene_keeps_the_limits() {
    let mut s = scene_with_face_cap(12);
    s.max_total_instances = 7;
    s.add_instances("peg", cube(), row(6, 3.0), None).expect("instances");
    let mapped = s.map_world_vertices(|v| v);
    assert_eq!(mapped.part_names().len(), 6);
    assert_eq!((mapped.max_total_faces, mapped.max_total_instances), (12, 7));
}

#[test]
fn converting_a_scene_checks_the_unpacked_faces() {
    use sculta_core::convert::{ConvertOptions, LoadedConversion};
    let convert = |cap| {
        let mut s = scene_with_face_cap(cap);
        s.add_instances("peg", cube(), row(6, 3.0), None).expect("instances");
        LoadedConversion::from_scene(s, "sculta", &ConvertOptions::default()).map(|c| c.scene)
    };
    assert_eq!(convert(36).expect("at the budget").part_names().len(), 6);
    let err = convert(35).expect_err("over the budget").to_string();
    assert!(err.contains("36 faces, exceeding safety budget (35)"), "{err}");
}

#[test]
fn checkpoints_stay_within_the_history_budget() {
    // History may hold twice the scene cap: 12 faces, or two boxes that are no longer live.
    let mut s = scene_with_face_cap(6);
    s.set_part("a", cube()).expect("part");
    for i in 0..10 {
        s.checkpoint(&format!("same{i}"));
    }
    assert!(s.eval_warnings.is_empty(), "one shared mesh: {:?}", s.eval_warnings);
    s.rollback("same0").expect("kept");

    let mut s = scene_with_face_cap(6);
    for i in 0..4 {
        s.set_part("a", cube()).expect("part");
        s.checkpoint(&format!("c{i}"));
    }
    assert_eq!(s.eval_warnings.len(), 1, "{:?}", s.eval_warnings);
    let warning = &s.eval_warnings[0];
    assert!(warning.contains("checkpoint(s) c0:") && warning.contains("(12 faces)"), "{warning}");
    assert!(s.rollback("c0").is_err());
    s.rollback("c1").expect("within the budget");
}

#[test]
fn undo_steps_stay_within_the_history_budget() {
    let mut s = scene_with_face_cap(6);
    for _ in 0..5 {
        s.with_transaction(|sc| sc.set_part("a", cube())).expect("edit");
    }
    assert!(s.eval_warnings.iter().any(|w| w.contains("undo step(s)")), "{:?}", s.eval_warnings);
    s.undo().expect("newest");
    s.undo().expect("second");
    assert!(s.undo().is_err());
}

#[test]
fn an_eval_that_trims_history_is_still_one_undo_step() {
    let sized = |n: usize| make_box(n as f64, 1.0, 1.0, 1);
    let mut s = scene_with_face_cap(6);
    for n in 1..=5 {
        s.with_transaction(|sc| sc.set_part("a", sized(n))).expect("edit");
    }
    s.eval_warnings.clear();
    s.with_transaction(|sc| {
        sc.checkpoint("before");
        sc.set_part("a", sized(6))?;
        sc.checkpoint("after");
        Ok::<(), sculta_core::SceneError>(())
    })
    .expect("edit with checkpoints");
    let told = s.eval_warnings.iter().filter(|w| w.contains("undo step(s)")).count();
    assert_eq!(told, 1, "{:?}", s.eval_warnings);
    s.undo().expect("the whole eval");
    let width = s.get_part("a").expect("part").aabb().size().x;
    assert!((width - 5.0).abs() < 1e-9, "{width}");
}

#[test]
fn undo_steps_that_hold_no_mesh_of_their_own_are_kept() {
    let mut s = scene_with_face_cap(6);
    for i in 0..4 {
        s.set_part("a", cube()).expect("part");
        s.checkpoint(&format!("c{i}"));
    }
    for i in 0..5 {
        s.with_transaction(|sc| {
            sc.set_scalar("n", f64::from(i));
            Ok::<(), sculta_core::SceneError>(())
        })
        .expect("edit");
    }
    for _ in 0..5 {
        s.undo().expect("a step that costs nothing");
    }
}

#[test]
fn a_rollback_keeps_the_warning_of_a_dropped_checkpoint() {
    let mut s = scene_with_face_cap(6);
    s.with_transaction(|sc| {
        for i in 0..4 {
            sc.set_part("a", cube())?;
            sc.checkpoint(&format!("c{i}"));
        }
        sc.rollback("c1")
    })
    .expect("edit");
    assert!(s.eval_warnings.iter().any(|w| w.contains("checkpoint(s) c0:")), "{:?}", s.eval_warnings);
}

#[test]
fn copies_of_a_part_share_its_mesh_in_the_budget() {
    let mut s = Scene::new();
    s.set_part("base", cube()).expect("part");
    s.max_total_faces = cube().faces.len();
    s.max_total_instances = 5;
    s.add_part_copies("copy", "base", row(5, 3.0)).expect("the copies store no more faces");
    assert_eq!(s.total_instance_count(), 5);
    assert!(s.add_part_copies("more", "base", row(1, 3.0)).is_err(), "the instance limit still holds");
    assert!(s.add_part_copies("copy", "none", row(1, 3.0)).is_err(), "an unknown part");
}
