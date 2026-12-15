//! A point written as one three-element tuple, such as `at=("a", 0, 0)`, reports the element
//! that is not a number, wherever that element sits, instead of "expected 3-tuple".
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn pipe_err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(_) => panic!("expected an error for: {src}"),
        Err(e) => e,
    }
}

#[test]
fn a_point_tuple_names_the_element_that_is_not_a_number() {
    for (src, want) in [
        (
            "c = box(1, 1, 1, at=(\"a\", 0, 0))",
            "line 1: box(): expected number",
        ),
        (
            "c = box(1, 1, 1, at=(0, \"a\", 0))",
            "line 1: box(): expected number",
        ),
        (
            "c = sphere(1, at=(true, 0, 0))",
            "line 1: sphere(): expected number",
        ),
        (
            "p = (\"a\", 0, 0)\nc = box(1, 1, 1, at=p)",
            "line 2: box(): expected number",
        ),
        (
            "c = box(1, 1, 1)\nd = sphere(0.5) | add(c, at=(\"a\", 0, 0))",
            "line 2: | add(): expected number",
        ),
    ] {
        assert_eq!(pipe_err(src), want, "{src}");
    }
}

#[test]
fn a_list_of_points_keeps_its_behaviour() {
    let mut s = Scene::new();
    eval_script(
        &mut s,
        Dialect::Pipe,
        "c = box(1, 1, 1, at=[(0, 0, 0), (2, 0, 0), (4, 0, 0)])",
    )
    .unwrap();
    assert_eq!(
        pipe_err("c = box(1, 1, 1, at=[(0, 0, 0), \"a\", (4, 0, 0)])"),
        "line 1: box(): expected 3-tuple (x, y, z)"
    );
    assert_eq!(
        pipe_err("c = box(1, 1, 1, at=((0, 0, 0), 1, 2))"),
        "line 1: box(): expected 3-tuple (x, y, z)"
    );
    assert_eq!(
        pipe_err("c = box(1, 1, 1, at=(1, (0, 0, 0), 2))"),
        "line 1: box(): expected number"
    );
}
