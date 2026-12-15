//! #490: exercises real geometry, not an injected warning or a fake kernel.
use sculta_core::boolean::BOOLEAN_APPROXIMATE_CODE as CODE;
use sculta_core::{Observation, Scene};
use sculta_lang::{eval_script_typed, Dialect};

const NEAR: &str = "p = box(2,2,2)|add(box(1,1,1)|rot(0,0,0.0000001),at=(1.499999,1,1.5))";
const CORNER: &str = "p = box(2,2,2) | add(box(1,1,1), at=(1.5,1.5,1.5))";
const EDGE: &str = "p = cyl(1,2,segs=64) | add(box(2,2,2),at=(2,0,0))";
const DIAMOND: &str = "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1,1,segs=4))";
const EXACT: &str = "p = box(2,2,2) | add(box(2,2,2), at=(1,0,0))";

fn eval(strict: bool, dialect: Dialect, src: &str) -> (Observation, Scene) {
    let mut s = Scene::new();
    s.strict_manifold = strict;
    let obs = eval_script_typed(&mut s, dialect, src).expect("script evaluates");
    (obs, s)
}
fn nudge_warnings(o: &Observation) -> Vec<&String> {
    o.warnings.iter().filter(|m| m.contains(CODE)).collect()
}

#[test]
fn issue_490_real_contact_cases_are_reported() {
    for (src, ideal) in [
        (NEAR, 9.0),
        (
            "p = box(2,2,2) | add(box(1,1,1) | rot(0,0,0.0000001),at=(1.499999,1.5,1.5))",
            9.0,
        ),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let err = eval_script_typed(&mut s, Dialect::Pipe, src).expect_err("strict rejects shift");
        assert!(
            err.is_invariant_violation() && err.to_string().contains(CODE),
            "{err}"
        );
        assert!(s.part_names().is_empty());
        assert!(!s.observe(0.0, None).boolean_approximate);

        let (o, _) = eval(false, Dialect::Pipe, src);
        assert!(o.ok && o.boolean_approximate, "{src}: {o:?}");
        let n = nudge_warnings(&o);
        assert_eq!(n.len(), 1, "{src}: {:?}", o.warnings);
        assert!(n[0].contains("line 1: | add()"));
        let d: f64 = n[0]
            .split("displacement=")
            .nth(1)
            .expect("distance field")
            .split_whitespace()
            .next()
            .expect("distance token")
            .parse()
            .expect("finite displacement");
        assert!(d > 1e-6 && d < 1e-3, "{d}");
        let inv = &o.parts["p"];
        assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0);
        assert!(
            (inv.volume - ideal).abs() < 0.01,
            "not an exactness assertion: {}",
            inv.volume
        );
        assert!((inv.volume - ideal).abs() > 1e-9, "fixture no longer exercises current approximate path; update the regression only after independent exactness validation");
    }
}

#[test]
fn exact_controls_are_clean_and_warning_has_correct_statement() {
    for strict in [false, true] {
        for src in [
            EXACT,
            CORNER,
            EDGE,
            DIAMOND,
            "p = cyl(2,2,segs=64) | cut(cyl(1,3,segs=64))",
            "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1.5,1,segs=4))",
        ] {
            let (o, _) = eval(strict, Dialect::Pipe, src);
            assert!(
                o.ok && !o.boolean_approximate && nudge_warnings(&o).is_empty(),
                "{src}: {o:?}"
            );
        }
    }
    let (o, _) = eval(
        false,
        Dialect::Pipe,
        &format!(
            "{}\n{}",
            NEAR.replace("p =", "a ="),
            EXACT.replace("p =", "b =")
        ),
    );
    assert_eq!(nudge_warnings(&o).len(), 1);
    assert!(nudge_warnings(&o)[0].starts_with("line 1:"));
    assert!((o.parts["b"].volume - 12.0).abs() < 1e-9);
    assert_eq!(o.parts["b"].components, 1);
}

#[test]
fn compact_named_and_inline_tools_and_nested_operations_are_reported() {
    for (dialect, src) in [
        (
            Dialect::Compact,
            "new a box 2 2 2\nnew b box 1 1 1 rot 0 0 0.0000001 @ 1.499999 1 1.5\nadd a b",
        ),
        (
            Dialect::Compact,
            "new a box 2 2 2\nadd a box 1 1 1 rot 0 0 0.0000001 @ 1.499999 1 1.5",
        ),
        (
            Dialect::Pipe,
            "p=union([box(2,2,2),box(1,1,1)|rot(0,0,0.0000001)|move(1.499999,1,1.5)])",
        ),
    ] {
        let (o, _) = eval(false, dialect, src);
        assert!(
            o.boolean_approximate && !nudge_warnings(&o).is_empty(),
            "{src}: {o:?}"
        );
        let mut s = Scene::new();
        s.strict_manifold = true;
        let err = eval_script_typed(&mut s, dialect, src).expect_err("strict rejects shift");
        assert!(
            err.is_invariant_violation() && err.to_string().contains(CODE),
            "{src}: {err}"
        );
        assert!(s.part_names().is_empty());
    }
}

#[test]
fn failed_transaction_and_scene_switch_do_not_lose_or_leak_nudges() {
    let mut s = Scene::new();
    eval_script_typed(&mut s, Dialect::Pipe, "base=box(1,1,1)").expect("base");
    let rev = s.revision();
    let fp = s.get_part("base").expect("base").geometry_fingerprint();
    assert!(eval_script_typed(&mut s, Dialect::Pipe, &format!("{NEAR}\nq=box(-1,1,1)")).is_err());
    assert_eq!(s.revision(), rev);
    assert_eq!(s.get_part("base").expect("base").geometry_fingerprint(), fp);
    assert!(!s.observe(0.0, None).boolean_approximate);
    assert!(s.get_part("p").is_err());
    let o = eval_script_typed(&mut s, Dialect::Pipe, NEAR).expect("permissive");
    assert!(o.boolean_approximate);
    let o =
        eval_script_typed(&mut s, Dialect::Pipe, "q=box(1,1,1,at=(10,0,0))").expect("next eval");
    assert!(o.boolean_approximate && !nudge_warnings(&o).is_empty());
    s.take_warnings();
    assert!(s.observe(0.0, None).boolean_approximate);
    assert!(s
        .lint(Default::default())
        .findings
        .iter()
        .any(|f| f.code == CODE));
    s.strict_manifold = true;
    let e = eval_script_typed(&mut s, Dialect::Pipe, EXACT).expect_err("prior shifted tool");
    assert!(e.is_invariant_violation() && e.to_string().contains(CODE));
    assert!(s.export_scene_bytes("stl").is_err());
    assert!(s.export_part_glb_bytes(None).is_err());
    // Undo the unrelated edit first, then the approximate union.
    s.undo().expect("undo");
    assert!(s.observe(0.0, None).boolean_approximate);
    s.undo().expect("undo union");
    assert!(!s.observe(0.0, None).boolean_approximate);
    let clean = eval_script_typed(&mut s, Dialect::Pipe, EXACT).expect("clean after undo");
    assert!(!clean.boolean_approximate);
    assert!(s.export_scene_bytes("stl").is_ok());
}

#[test]
fn direct_parser_public_entries_enforce_strict_mode() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let err = sculta_lang::pipeline::eval_pipe_typed(&mut s, NEAR).expect_err("pipe direct");
    assert!(err.is_invariant_violation() && err.to_string().contains(CODE));
    assert!(s.part_names().is_empty());
    let err = sculta_lang::compact::eval_compact(
        &mut s,
        "new a box 2 2 2\nadd a box 1 1 1 rot 0 0 0.0000001 @ 1.499999 1 1.5",
    )
    .expect_err("compact direct");
    assert!(err.contains(CODE));
    assert!(s.part_names().is_empty());
}
