//! Upstream PR #240's case: a dense union that once left a 4-edge crack where two seam
//! intersection points nearly coincided (about 5e-5 of the part apart). The fork's exact
//! Boolean closes it without PR #240's weld fallback (FORMA-0022).

use sculta_core::invariants::MeshInvariants;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn dense_union_seam_is_exact_and_watertight() {
    let mut s = Scene::new();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "x = sphere(1.60) | subsurf(1) | subsurf(1) | subsurf(1) | add(cyl(1.19,3.14), at=(-0.72,-1.00,-2.34))",
    )
    .expect("union evaluates");
    let inv = MeshInvariants::compute(s.get_part("x").expect("part x"));
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert!(!obs.boolean_approximate, "the union needed a nudged tool: {}", obs.text);
}
