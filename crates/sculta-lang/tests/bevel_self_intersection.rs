//! #241: a bevel squeezed to ~0 width folded faces through each other. The surface stayed
//! closed, so the next boolean failed with a hint about the cutter. bevel now reports it.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn issue_241_squeezed_bevel_reports_folded_faces() {
    let mut s = Scene::new();
    let err = eval_script(&mut s, Dialect::Pipe, "x = gear(17, module=0.21, h=0.72) | subsurf(1) | bevel(\"all\", 0.16)")
        .unwrap_err();
    assert!(err.contains("folds faces through each other"), "{err}");
    // Bevels with room to spare are unaffected.
    eval_script(&mut s, Dialect::Pipe, "y = gear(12, module=0.5, h=0.5) | bevel(\"all\", 0.05)").unwrap();
    eval_script(&mut s, Dialect::Pipe, "z = box(2, 2, 1) | bevel(\"all\", 0.2)").unwrap();
}
