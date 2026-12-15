//! #535: a revolve profile that never reaches the axis (a ring's cross-section) was joined to the
//! axis and filled solid with no diagnostic. It now warns and says how to get the ring. Ending the
//! profile on its first point revolves it as a ring.

use sculta_core::invariants::MeshInvariants;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn eval(script: &str) -> (Scene, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs =
        eval_script(&mut s, Dialect::Pipe, script).unwrap_or_else(|e| panic!("{script}: {e}"));
    assert!(obs.ok, "{}", obs.text);
    (s, obs.warnings)
}

fn fill_warnings(w: &[String]) -> usize {
    w.iter().filter(|w| w.contains("never reaches r=0")).count()
}

#[test]
fn ring_profiles_from_the_issue_warn() {
    for prof in [
        "[(5,0),(10,0),(10,5),(5,5)]",
        "[(5,5),(10,5),(10,0),(5,0)]",
        "[(20,0),(25,0),(25,9),(11,9)]",
    ] {
        let (_, w) = eval(&format!("units(\"mm\")\nr = revolve({prof}, segs=128)"));
        assert_eq!(fill_warnings(&w), 1, "{prof}: {w:?}");
        assert!(w[0].contains("end the profile on its first point"), "{w:?}");
    }
}

#[test]
fn closing_the_profile_on_its_first_point_gives_the_ring() {
    let (s, w) = eval("units(\"mm\")\nr = revolve([(5,0),(10,0),(10,5),(5,5),(5,0)], segs=128)");
    assert_eq!(fill_warnings(&w), 0, "{w:?}");
    let inv = MeshInvariants::compute(s.get_part("r").unwrap());
    // 128-gon annulus, r 5..10, h 5 (the value given in #535).
    let want = 0.5 * 128.0 * (2.0 * std::f64::consts::PI / 128.0).sin() * (100.0 - 25.0) * 5.0;
    assert!(inv.watertight && inv.genus == 1, "{inv:?}");
    assert!(
        (inv.volume - want).abs() < 1e-6 * want,
        "{} vs {want}",
        inv.volume
    );
}

#[test]
fn intended_fills_stay_quiet() {
    for prof in [
        // Two points: a cylinder.
        "[(4,0),(4,1)]",
        // Touches the axis.
        "[(0,0),(1,0),(1,2)]",
        // Stepped tower and spool: the straight closing edge would cut across the steps.
        "[(40,0),(40,10),(32,10),(32,20),(24,20),(24,30),(16,30),(16,40)]",
        "[(30,0),(30,5),(14,5),(14,35),(30,35),(30,40)]",
        "[(34,0),(34,3),(22,9),(22,13),(34,19),(34,22),(12,22),(12,26)]",
        // Mug: the axis fill is only the floor, between z=0 and z=0.14.
        "[(0.6,0),(0.6,1.4),(0.48,1.4),(0.48,0.14)]",
    ] {
        let (_, w) = eval(&format!("p = revolve({prof})"));
        assert_eq!(fill_warnings(&w), 0, "{prof}: {w:?}");
    }
}

#[test]
fn compact_dialect_warns_too() {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Compact, "new r rev 32 5,0 10,0 10,5 5,5").unwrap();
    assert_eq!(fill_warnings(&obs.warnings), 1, "{:?}", obs.warnings);
    assert!(obs.warnings[0].contains("repeat 5,0 "));
    let closed = eval_script(
        &mut s,
        Dialect::Compact,
        "new ring rev 32 5,0 10,0 10,5 5,5 5,0",
    )
    .unwrap();
    assert!(closed.warnings.is_empty());
    assert_eq!(
        MeshInvariants::compute(s.get_part("ring").unwrap()).genus,
        1
    );
}

#[test]
fn scene_warns_for_translated_profile_after_removing_duplicates() {
    let mut s = Scene::new();
    let z = 10_000_000.0;
    let profile = [(5., z), (5., z), (10., z), (10., z + 5.), (5., z + 5.)];
    let inv = s
        .add_revolve("ring", &profile, 32, sculta_core::math::Vec3::ZERO)
        .unwrap();
    assert_eq!(inv.genus, 0);
    let warnings = s.take_warnings();
    assert_eq!(fill_warnings(&warnings), 1);
    assert!(warnings[0].contains("(5, 10000000)"));
}
