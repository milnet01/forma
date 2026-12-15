use sculta_core::boolean::{
    boolean_batch, boolean_op, boolean_op_certified, boolean_op_owned_certified, with_tool_nudge_report, BoolOp,
    BOOLEAN_APPROXIMATE_CODE,
};
use sculta_core::math::Vec3;
use sculta_core::primitives::make_box;
use sculta_core::{PolyMesh, Scene};

fn fixtures() -> (PolyMesh, PolyMesh) {
    let a = make_box(2.0, 2.0, 2.0, 1);
    let mut b = make_box(1.0, 1.0, 1.0, 2);
    b.rotate_deg(0.0, 0.0, 1e-7);
    b.translate(Vec3::new(1.499999, 1.0, 1.5));
    (a, b)
}

#[test]
fn raw_owned_borrowed_batch_report_in_scope_and_keep_behaviour_outside() {
    let (a, b) = fixtures();
    let fp = (a.geometry_fingerprint(), b.geometry_fingerprint());
    // Unscoped library calls keep their behaviour (same geometry, no error); the scope adds the report.
    let raw = boolean_op(&a, &b, BoolOp::Union, None, 3).expect("unscoped call behaves as before");
    let (m, r) = with_tool_nudge_report(|| boolean_op(&a, &b, BoolOp::Union, None, 3)).expect("reported borrowed");
    assert!(!r.is_empty());
    assert_eq!(raw.geometry_fingerprint(), m.geometry_fingerprint());
    assert!(!format!("{r:?}").is_empty() && BOOLEAN_APPROXIMATE_CODE.starts_with("SCULTA_"));
    assert!((m.signed_volume().abs() - 9.0).abs() > 1e-9);
    let (_, r) = with_tool_nudge_report(|| boolean_op_certified(&a, None, &b, BoolOp::Union, None, 3))
        .expect("reported certified");
    assert!(!r.is_empty());
    let (_, r) = with_tool_nudge_report(|| boolean_op_owned_certified(a.clone(), None, &b, BoolOp::Union, None, 3))
        .expect("reported owned");
    assert!(!r.is_empty());
    boolean_batch(&a, std::slice::from_ref(&b), BoolOp::Union, None, 3).expect("unscoped batch behaves as before");
    let (_, r) = with_tool_nudge_report(|| boolean_batch(&a, std::slice::from_ref(&b), BoolOp::Union, None, 3))
        .expect("reported batch");
    assert!(!r.is_empty());
    assert_eq!((a.geometry_fingerprint(), b.geometry_fingerprint()), fp);
    let mut c = make_box(2.0, 2.0, 2.0, 2);
    c.translate(Vec3::new(1.0, 0.0, 0.0));
    let (exact, r) = with_tool_nudge_report(|| boolean_op(&a, &c, BoolOp::Union, None, 3)).expect("exact");
    assert!(r.is_empty());
    assert!((exact.signed_volume().abs() - 12.0).abs() < 1e-9);
}

#[test]
fn scene_direct_strict_does_not_replace_or_consume_operands() {
    let (a, b) = fixtures();
    for strict in [true, false] {
        let mut s = Scene::new();
        s.strict_manifold = strict;
        s.set_part("a", a.clone()).expect("a");
        s.set_part("b", b.clone()).expect("b");
        let rev = s.revision();
        let result = s.boolean_parts("a", "b", BoolOp::Union, false);
        if strict {
            assert!(result
                .expect_err("strict")
                .to_string()
                .contains(BOOLEAN_APPROXIMATE_CODE));
            assert_eq!(s.revision(), rev);
            assert_eq!(
                s.get_part("a").expect("a").geometry_fingerprint(),
                a.geometry_fingerprint()
            );
            assert_eq!(
                s.get_part("b").expect("b").geometry_fingerprint(),
                b.geometry_fingerprint()
            );
            assert!(!s.observe(0.0, None).boolean_approximate);
        } else {
            result.expect("permissive");
            assert!(s.get_part("b").is_err());
            assert!(s.observe(0.0, None).boolean_approximate);
        }
    }
}
