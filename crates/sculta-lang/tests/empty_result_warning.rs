//! #242: with strict mode off, an empty boolean result was reported only as ERR and an invalid
//! part. It now gets the same explanation strict mode gives.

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
