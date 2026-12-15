//! #490: exercise each perturbation branch and check that exact controls stay quiet.

use sculta_core::boolean::{boolean_op, with_tool_nudge_report, BoolOp, ToolNudge, ToolNudgeKind};
use sculta_core::math::Vec3;
use sculta_core::primitives::{make_box, make_cylinder, make_sphere};
use sculta_core::PolyMesh;

fn run(a: &PolyMesh, b: &PolyMesh, op: BoolOp) -> (PolyMesh, Vec<ToolNudge>) {
    with_tool_nudge_report(|| boolean_op(a, b, op, None, 3)).expect("reported boolean")
}

fn moved_box(size: f64, at: Vec3, rz: f64) -> PolyMesh {
    let mut b = make_box(size, size, size, 2);
    if rz != 0.0 {
        b.rotate_deg(0.0, 0.0, rz);
    }
    b.translate(at);
    b
}

fn kinds(r: &[ToolNudge]) -> Vec<ToolNudgeKind> {
    r.iter().map(|e| e.kind).collect()
}

fn assert_displacement_in_range(r: &[ToolNudge], size: f64) {
    for e in r {
        let d = e.displacement.expect("finite displacement");
        assert!(d > 1e-7 * size && d < 1e-3 * size, "{e:?}");
    }
}

/// A tiny rotation and shallow overlap reach the fallback. Unrotated touching
/// boxes now have an exact path, including the original #490 example.
#[test]
fn detached_and_global_retries_are_reported() {
    let a = make_box(2.0, 2.0, 2.0, 1);
    for (y, expected) in [(1.5, ToolNudgeKind::Detached), (1.0, ToolNudgeKind::Global)] {
        let b = moved_box(1.0, Vec3::new(1.499999, y, 1.5), 1e-7);
        let (_, r) = run(&a, &b, BoolOp::Union);
        assert_eq!(kinds(&r), vec![expected]);
        assert_displacement_in_range(&r, 1.0);
    }
}

#[test]
fn localized_retry_is_reported_in_model_units() {
    let s = 1e-3;
    let a = make_sphere(s, 24, 12, 1);
    let b = moved_box(s, Vec3::new(0.49999 * s, 0.5 * s, 0.5 * s), 0.0);
    let (_, r) = run(&a, &b, BoolOp::Union);
    assert_eq!(kinds(&r), vec![ToolNudgeKind::Localized]);
    assert_displacement_in_range(&r, s);
}

/// Nearly face-touching cubes intersected: the nudged result is a thin slab and is suppressed to empty.
/// The empty result must still disclose the suppression heuristic.
#[test]
fn thin_result_suppression_is_reported() {
    let a = make_box(2.0, 2.0, 2.0, 1);
    let b = moved_box(1.0, Vec3::new(1.5, 0.0, 0.0), 1e-7);
    let (m, r) = run(&a, &b, BoolOp::Intersect);
    assert_eq!(kinds(&r), vec![ToolNudgeKind::ThinResultSuppressed]);
    assert!(m.faces.is_empty());
}

/// For nearly coincident spheres every attempt leaves bad edges. Report the
/// accepted best candidate even though it is unsuitable for strict mode.
#[test]
fn best_effort_fallback_is_reported() {
    let a = make_sphere(1.0, 24, 12, 1);
    let mut b = make_sphere(1.0, 24, 12, 2);
    b.translate(Vec3::new(1e-6, 0.0, 1e-6));
    let (_, r) = run(&a, &b, BoolOp::Difference);
    assert_eq!(kinds(&r), vec![ToolNudgeKind::BestEffort]);
    assert_displacement_in_range(&r, 1.0);
}

/// Controls: the same shapes overlapping properly take the exact pass and report nothing.
#[test]
fn exact_controls_report_nothing() {
    let a = make_box(2.0, 2.0, 2.0, 1);
    for op in [BoolOp::Union, BoolOp::Difference, BoolOp::Intersect] {
        let (_, r) = run(&a, &moved_box(1.0, Vec3::new(1.0, 0.25, 0.25), 0.0), op);
        assert!(r.is_empty(), "{op:?}: {r:?}");
    }
    let c = make_cylinder(1.0, 2.0, 64, 1);
    let (_, r) = run(&c, &moved_box(1.0, Vec3::new(1.25, 0.0, 0.0), 0.0), BoolOp::Union);
    assert!(r.is_empty(), "{r:?}");
}

/// Scene policy for the suppression branch: it returns no geometry, so it is reported but does not
/// mark the result or the session approximate. Strict mode keeps its existing "empty result" error.
#[test]
fn thin_result_suppression_is_a_note_not_an_approximation() {
    use sculta_core::boolean::BOOLEAN_APPROXIMATE_CODE;
    use sculta_core::Scene;
    let a = make_box(2.0, 2.0, 2.0, 1);
    let b = moved_box(1.0, Vec3::new(1.5, 0.0, 0.0), 1e-7);

    let mut s = Scene::new();
    s.set_part("a", a.clone()).expect("a");
    s.set_part("b", b.clone()).expect("b");
    let _ = s.boolean_parts("a", "b", BoolOp::Intersect, false);
    let obs = s.observe(0.0, None);
    assert!(!obs.boolean_approximate, "{obs:?}");
    assert!(
        obs.warnings.iter().any(|w| w.contains("thin-result suppressions=1")),
        "{:?}",
        obs.warnings
    );
    assert!(
        !obs.warnings.iter().any(|w| w.contains(BOOLEAN_APPROXIMATE_CODE)),
        "{:?}",
        obs.warnings
    );

    let mut s = Scene::new();
    s.strict_manifold = true;
    s.set_part("a", a).expect("a");
    s.set_part("b", b).expect("b");
    let err = s
        .boolean_parts("a", "b", BoolOp::Intersect, false)
        .expect_err("strict empty")
        .to_string();
    assert!(
        err.contains("empty result") && !err.contains(BOOLEAN_APPROXIMATE_CODE),
        "{err}"
    );
    // The session is not tainted: a later exact operation is still accepted under strict.
    s.add_box("c", 2.0, 2.0, 2.0, Vec3::ZERO).expect("c");
    s.add_box("d", 1.0, 1.0, 1.0, Vec3::new(1.0, 0.25, 0.25)).expect("d");
    s.boolean_parts("c", "d", BoolOp::Union, false)
        .expect("exact op after a suppression");
    assert!(!s.observe(0.0, None).boolean_approximate);
}
