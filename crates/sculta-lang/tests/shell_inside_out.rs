//! Where a part is thinner than the shell wall, the inner surface ran past the middle and came
//! out mirrored: the shell looked closed, passed the self-intersection check, and the next
//! boolean on it failed. shell() now reports it.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn shell_reports_an_inside_out_inner_wall() {
    for src in [
        // The narrow end of the cone (r=0.16) is thinner than the wall.
        "a = cone(0.16, 0.72, 1.90) | shell(0.28)",
        // A thin rod (r=0.22) joined to a torus, wall 0.21 (mitered past the axis).
        "a = cyl(0.22, 1.06) | add(torus(0.53, 0.32), at=(-0.56, 1.03, -1.68)) | shell(0.21)",
    ] {
        let mut s = Scene::new();
        let err = eval_script(&mut s, Dialect::Pipe, src).unwrap_err();
        assert!(err.contains("inside out"), "{src}: {err}");
    }
    // Walls that fit keep working, and booleans on them too.
    for src in [
        "a = cone(0.16, 0.72, 1.90) | shell(0.1) | add(box(0.5, 0.5, 0.5), at=(0, 0, 0.1))",
        "a = cyl(1, 2) | shell(0.1)",
        "a = sphere(1) | shell(0.1, open_top=false)",
        "a = gear(12, module=0.5, h=0.5) | shell(0.1)",
    ] {
        let mut s = Scene::new();
        eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    }
}
