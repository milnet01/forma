use sculta_core::{Scene, Unit};
use sculta_lang::{eval_script, Dialect};

#[test]
fn undo_then_edit_restores_the_entire_pre_eval_history() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "a = box(2,2,2)").unwrap();
    eval_script(&mut s, Dialect::Pipe, "undo()\nc = box(1,1,5)").unwrap();
    assert_eq!(s.part_names(), ["c"]);
    s.undo().unwrap();
    assert_eq!(s.part_names(), ["a"]);
    s.undo().unwrap();
    assert!(s.part_names().is_empty());
    assert!(s.undo().is_err());
}

#[test]
fn queries_and_checkpoints_keep_the_last_edit_undoable() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "a = box(2,2,2)").unwrap();
    let rev = s.revision();
    let obs = eval_script(&mut s, Dialect::Pipe, "section(a,0)").unwrap();
    assert!(obs.text.contains("query: section(a"));
    assert!(!s.observe(0.0, None).text.contains("query:"));
    eval_script(&mut s, Dialect::Compact, "ckpt saved").unwrap();
    assert_eq!(s.revision(), rev);
    s.undo().unwrap();
    assert!(s.part_names().is_empty());
    s.rollback("saved").unwrap();
    assert_eq!(s.part_names(), ["a"]);
}

#[test]
fn multiple_undos_without_an_edit_do_not_create_another_frame() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "w = 2").unwrap();
    eval_script(&mut s, Dialect::Pipe, "units(\"mm\")").unwrap();
    eval_script(&mut s, Dialect::Pipe, "w = 3").unwrap();
    eval_script(&mut s, Dialect::Compact, "undo\nundo").unwrap();
    assert_eq!(s.get_scalar("w"), Some(2.0));
    assert_eq!(s.unit, Unit::default());
    s.undo().unwrap();
    assert_eq!(s.get_scalar("w"), None);
}

#[test]
fn settings_and_scalars_changed_after_undo_count_as_edits() {
    for edit in ["w = 2", "units(\"mm\")", "pivot(\"base\")"] {
        let mut s = Scene::new();
        eval_script(&mut s, Dialect::Pipe, "a = box(2,2,2)").unwrap();
        eval_script(&mut s, Dialect::Pipe, &format!("undo()\n{edit}")).unwrap();
        s.undo().unwrap();
        assert_eq!(s.part_names(), ["a"], "{edit}");
        assert_eq!(s.get_scalar("w"), None);
        assert_eq!(s.unit, Unit::default());
        assert_eq!(s.export_settings, Default::default());
    }
}
