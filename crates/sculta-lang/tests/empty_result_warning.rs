//! #242: with strict mode off, an empty boolean result was reported only as ERR and an invalid
//! part. It now gets the same explanation strict mode gives, and so does an open or
//! non-manifold part.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn issue_242_empty_result_is_explained() {
    let mut s = Scene::new();
    s.strict_manifold = false;
    eval_script(&mut s, Dialect::Pipe, "x = box(1, 1, 1) | intersect(box(1, 1, 1), at=(5, 0, 0))").unwrap();
    let obs = s.observe(0.0, None);
    let w = obs.warnings.join(" | ");
    assert!(w.contains("part 'x' is empty") && w.contains("do not overlap"), "{w}");
    assert!(!w.contains("invalid solid"), "{w}");
}

#[test]
fn open_part_warning_gives_the_bad_edges_strict_mode_names() {
    let faces = "f 1 4 3 2\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
    let verts = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n";
    let mut scene = Scene::new();
    scene.insert_asset("open_box.obj", format!("{verts}{faces}").into_bytes());
    let script = r#"cup = load("open_box.obj")"#;
    scene.strict_manifold = true;
    let err = eval_script(&mut scene, Dialect::Pipe, script).unwrap_err();
    scene.strict_manifold = false;
    let obs = eval_script(&mut scene, Dialect::Pipe, script).unwrap();
    let warning = obs.warnings.join(" | ");
    assert!(warning.contains("part 'cup' invalid solid") && warning.contains("B=4"), "{warning}");
    let diagnosis = "at (0.500, 0.500, 1.000) [4 bad edges, coplanar at z=1.000]";
    for message in [&err, &warning] {
        assert!(message.contains(diagnosis) && message.contains("| solidify(t)"), "{message}");
    }
    assert_eq!(scene.observe(0.0, None).warnings, obs.warnings);

    let moved = eval_script(&mut scene, Dialect::Pipe, "cup = cup | move(0,0,2)").unwrap();
    let warning = moved.warnings.join(" | ");
    assert!(warning.contains("coplanar at z=3.000") && !warning.contains(diagnosis), "{warning}");
}
