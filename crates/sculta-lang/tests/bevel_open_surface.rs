//! A bevel whose width collapses to ~0 (no room between the selected edges) tore a closed solid
//! open. It now reports that instead of returning an open surface.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn bevel_never_opens_a_closed_solid() {
    for src in [
        "x = torus(0.69,0.39) | cut(torus(0.70,0.20), at=(-0.89,-1.57,-0.02)) | bevel(\"all\", 0.10)",
        "x = gear(22, module=0.64, h=0.14) | bevel(\"all\", 0.24) | bevel(\"all\", 0.22) | bevel(\"top_rim\", 0.29)",
    ] {
        let mut s = Scene::new();
        let err = eval_script(&mut s, Dialect::Pipe, src).unwrap_err();
        assert!(err.contains("would leave an open surface"), "{err}");
    }
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "y = box(2, 2, 1) | bevel(\"all\", 0.2)").unwrap();
}
