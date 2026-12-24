use sculta_core::{
    export::write_stl_binary_bytes,
    import::read_stl_bytes,
    invariants::MeshInvariants,
    Scene,
};
use sculta_lang::{eval_script, eval_script_typed, Dialect};

#[test]
fn issue_898_bevel_superellipse_shape_in_sculta_pipe() {
    // Default shape=0.5 matches existing circular bevel identically.
    let mut s_def = Scene::new();
    let mut s_half = Scene::new();
    let outline = "[(0.2*cos(i*pi/24), 0.3*sin(i*pi/24)) for i in range(48)]";
    eval_script_typed(
        &mut s_def,
        Dialect::Pipe,
        &format!("seat = extrude2d({outline}, 0, 0.35) | bevel(top_rim, 0.04, segs=12)"),
    )
    .expect("eval default bevel");
    eval_script_typed(
        &mut s_half,
        Dialect::Pipe,
        &format!("seat = extrude2d({outline}, 0, 0.35) | bevel(top_rim, 0.04, segs=12, shape=0.5)"),
    )
    .expect("eval shape=0.5 bevel");
    let m_def = s_def.get_part("seat").expect("seat def");
    let m_half = s_half.get_part("seat").expect("seat half");
    assert_eq!(m_def.verts.len(), m_half.verts.len());
    assert_eq!(m_def.faces.len(), m_half.faces.len());
    for (a, b) in m_def.verts.iter().zip(&m_half.verts) {
        assert!((*a - *b).len() < 1e-12, "shape=0.5 must match default");
    }

    // shape=0.6 (r > 2, G2 zero-curvature join) produces a fuller superellipse shoulder than shape=0.5
    // and honors segs=12 without clamping to 8.
    let mut s_g2 = Scene::new();
    let obs_g2 = eval_script_typed(
        &mut s_g2,
        Dialect::Pipe,
        &format!(
            "seat = extrude2d({outline}, 0, 0.35) | bevel(top_rim, 0.04, segs=12, shape=0.6) | bevel(bottom_rim, 0.02, segs=8, shape=0.6)"
        ),
    )
    .expect("eval shape=0.6 bevel");
    assert!(obs_g2.ok);
    assert!(
        obs_g2.warnings.is_empty(),
        "segs=12 on top_rim must not clamp: {:?}",
        obs_g2.warnings
    );
    let m_g2 = s_g2.get_part("seat").expect("seat g2");
    assert!(MeshInvariants::compute(m_g2).is_valid_solid());
    // Higher exponent superellipse (shape=0.6) fills more volume near the corner than circular (shape=0.5).
    let mut s_circ_both = Scene::new();
    eval_script_typed(
        &mut s_circ_both,
        Dialect::Pipe,
        &format!(
            "seat = extrude2d({outline}, 0, 0.35) | bevel(top_rim, 0.04, segs=12, shape=0.5) | bevel(bottom_rim, 0.02, segs=8, shape=0.5)"
        ),
    )
    .expect("eval shape=0.5 both");
    let vol_circ = s_circ_both.get_part("seat").expect("seat").signed_volume();
    let vol_g2 = m_g2.signed_volume();
    assert!(
        vol_g2 > vol_circ,
        "shape=0.6 squircle volume ({vol_g2:.6}) must exceed circular ({vol_circ:.6})"
    );

    // Invalid shape values are rejected cleanly.
    let mut s_bad = Scene::new();
    assert!(
        eval_script_typed(
            &mut s_bad,
            Dialect::Pipe,
            "b = box(1,1,1) | bevel(top_rim, 0.1, segs=4, shape=1.2)"
        )
        .is_err()
    );
}

#[test]
fn issue_880_chord_tol_sets_circular_segs_and_reports_achieved_bound() {
    // Ø20 bore with 0.01 mm chord error budget must admit a Ø19.98 gauge (inscribed dia >= 19.98 mm).
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    let obs = eval_script_typed(
        &mut scene,
        Dialect::Pipe,
        r#"
units("mm")
chord_tol(0.01)
ring = cyl(16, 8) | cut(cyl(10, 12, segs=32))
"#,
    )
    .expect("eval with chord_tol");
    assert!(obs.ok, "strict eval with reachable chord_tol must pass: {obs:?}");
    assert!(
        !obs.chord_features.is_empty(),
        "chord_features must report achieved per-feature bounds"
    );
    let bore_rep = obs
        .chord_features
        .iter()
        .find(|f| f.kind == "bore")
        .expect("bore chord report");
    assert!(bore_rep.met, "bore chord budget not met: {bore_rep:?}");
    assert!(
        bore_rep.achieved_dev <= 0.01 + 1e-9,
        "achieved_dev={} > 0.01",
        bore_rep.achieved_dev
    );

    // Export to STL and measure actual inscribed diameter from exported triangles.
    let ring = scene.get_part("ring").expect("ring");
    let stl = write_stl_binary_bytes(ring).expect("write_stl");
    let rt = read_stl_bytes(&stl).expect("read_stl");
    // Measure minimum radial distance to inner bore wall edge midpoints (r < 12 mm).
    let mut min_bore_r = f64::INFINITY;
    for f in &rt.faces {
        let n = f.verts.len();
        for i in 0..n {
            let p0 = rt.verts[f.verts[i]];
            let p1 = rt.verts[f.verts[(i + 1) % n]];
            if (p0.z - p1.z).abs() < 1e-3 && p0.x.hypot(p0.y) < 12.0 && p1.x.hypot(p1.y) < 12.0 {
                let mid = (p0 + p1) * 0.5;
                let r = mid.x.hypot(mid.y);
                if r > 5.0 && r < min_bore_r {
                    min_bore_r = r;
                }
            }
        }
    }
    let inscribed_dia = 2.0 * min_bore_r;
    assert!(
        inscribed_dia >= 19.98,
        "Ø20 bore with 0.01 mm budget must admit Ø19.98 gauge (got inscribed dia {inscribed_dia:.6} mm)"
    );

    // Tight budget needing > 128 segs (0.001 mm on r=10 -> ~223 segs) lifts past 128 cleanly.
    let mut s_tight = Scene::new();
    s_tight.strict_manifold = true;
    let obs_tight = eval_script_typed(
        &mut s_tight,
        Dialect::Pipe,
        r#"
units("mm")
chord_tol(0.001)
pin = cyl(10, 8, segs=32)
"#,
    )
    .expect("eval tight chord_tol");
    assert!(obs_tight.ok);
    let pin_rep = obs_tight.chord_features.first().expect("pin chord report");
    assert!(pin_rep.met && pin_rep.achieved_dev <= 0.001 + 1e-9);

    // Impossible budget (exceeds 1024-seg hard cap) fails strict mode explicitly.
    let mut s_cap = Scene::new();
    s_cap.strict_manifold = true;
    let obs_cap = eval_script_typed(
        &mut s_cap,
        Dialect::Pipe,
        r#"
units("mm")
chord_tol(0.000001)
pin = cyl(10, 8, segs=32)
"#,
    )
    .expect("eval capped chord_tol");
    assert!(
        !obs_cap.ok,
        "strict mode must report failure when hard cap prevents meeting chord_tol"
    );
    assert!(
        obs_cap.warnings.iter().any(|w| w.contains("chord_tol")),
        "missing chord_tol cap warning: {:?}",
        obs_cap.warnings
    );
}

fn strict_scene() -> Scene {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    scene
}

#[test]
fn chord_tol_is_undone_with_the_eval_that_set_it() {
    let mut s = strict_scene();
    eval_script(&mut s, Dialect::Pipe, "units(\"mm\")\na = box(1,1,1)").expect("first eval");

    // A failed eval, an undo and a rollback each forget the tolerance and that it was not reached.
    let failing = "chord_tol(0.000000001)\nc = cyl(1,1)\nd = nothing_here(1)";
    eval_script(&mut s, Dialect::Pipe, failing).expect_err("unknown call");
    assert_eq!(s.chord_tol(), None);
    let obs = eval_script_typed(&mut s, Dialect::Pipe, "b = box(1,1,1)").expect("clean eval");
    assert!(obs.ok, "{obs:?}");

    eval_script(&mut s, Dialect::Pipe, "checkpoint(\"before\")").expect("checkpoint");
    eval_script(&mut s, Dialect::Pipe, "chord_tol(0.000000001)\nc = cyl(1,1)").expect("capped");
    eval_script(&mut s, Dialect::Pipe, "rollback(\"before\")").expect("rollback");
    assert_eq!(s.chord_tol(), None);
    let obs = eval_script_typed(&mut s, Dialect::Pipe, "e = box(1,1,1)").expect("eval after rollback");
    assert!(obs.ok, "{obs:?}");

    eval_script(&mut s, Dialect::Pipe, "chord_tol(0.01)").expect("tolerance alone");
    eval_script(&mut s, Dialect::Pipe, "undo()").expect("undo");
    assert_eq!(s.chord_tol(), None);
}

#[test]
fn chord_tol_reaches_gear_bores_and_the_compact_dialect() {
    let gear = "units(\"mm\")\nchord_tol(0.001)\ng = gear(20,1,1,20,2)";
    let obs = eval_script_typed(&mut strict_scene(), Dialect::Pipe, gear).expect("gear");
    assert!(obs.ok, "{:?}", obs.warnings);

    let compact = "units mm\nnew c cyl 10 5\nnew k cone 10 5 5\nnew s sph 10\nnew t tor 10 2\nnew r rev 32 0,0 10,0 0,5";
    let faces = |tol: Option<f64>| {
        let mut s = strict_scene();
        s.set_chord_tol(tol);
        let obs = eval_script_typed(&mut s, Dialect::Compact, compact).expect("compact");
        assert!(obs.ok, "{:?}", obs.warnings);
        ["c", "k", "s", "t", "r"].map(|p| s.get_part(p).expect("part").faces.len())
    };
    let (plain, fine) = (faces(None), faces(Some(0.01)));
    assert!(plain.iter().zip(&fine).all(|(p, f)| f > p), "{plain:?} against {fine:?}");
}

#[test]
fn chord_tol_reaches_tubes_ellipses_and_slots() {
    // Each is held against its true size: the cut a flat side makes must stay within the tolerance.
    let tol = 0.001;
    let shapes = [
        ("tube([(0,0,0),(0,0,50)], r=5)", std::f64::consts::PI * 25.0 * 50.0),
        ("arc_tube(rx=20, r=5, start=0, end=180)", std::f64::consts::PI * 25.0 * std::f64::consts::PI * 20.0),
        ("extrude2d(ellipse2d(20, 10), 0, 5)", std::f64::consts::PI * 200.0 * 5.0),
        ("extrude2d(slot2d(40, 10), 0, 5)", (300.0 + std::f64::consts::PI * 25.0) * 5.0),
    ];
    for (shape, true_volume) in shapes {
        let missing = |tol: Option<f64>| {
            let mut s = strict_scene();
            s.set_chord_tol(tol);
            let obs = eval_script_typed(&mut s, Dialect::Pipe, &format!("units(\"mm\")\np = {shape}")).expect(shape);
            assert!(obs.ok, "{shape}: {:?}", obs.warnings);
            1.0 - s.get_part("p").expect("part").signed_volume() / true_volume
        };
        let (plain, fine) = (missing(None), missing(Some(tol)));
        assert!(plain > 0.001 && (0.0..0.0006).contains(&fine), "{shape}: {plain} without, {fine} with");
    }

    let mut s = strict_scene();
    let out_of_reach = "units(\"mm\")\nchord_tol(0.0000001)\np = tube([(0,0,0),(0,0,50)], r=5)";
    let obs = eval_script_typed(&mut s, Dialect::Pipe, out_of_reach).expect("tube");
    assert!(!obs.ok && obs.warnings.iter().any(|w| w.contains("tube: chord_tol")), "{:?}", obs.warnings);

    let faces = |tol: Option<f64>| {
        let mut s = strict_scene();
        s.set_chord_tol(tol);
        eval_script(&mut s, Dialect::Compact, "units mm\nnew t tube 5 0,0,0 0,0,50\nnew a arc 0 0 0 20 20 0 180 5").expect("compact");
        ["t", "a"].map(|p| s.get_part(p).expect("part").faces.len())
    };
    let (plain, fine) = (faces(None), faces(Some(tol)));
    assert!(plain.iter().zip(&fine).all(|(p, f)| f > p), "{plain:?} against {fine:?}");
}

#[test]
fn a_clamped_count_warns_with_the_limit_in_force() {
    let warnings = |script: &str| {
        let mut s = Scene::new();
        eval_script_typed(&mut s, Dialect::Pipe, script).expect(script).warnings
    };
    let w = warnings("chord_tol(0.1)\nc = cyl(1,1,segs=5000)");
    assert!(w.iter().any(|w| w.contains("segs=5000 clamped to 1024")), "{w:?}");
    let w = warnings("chord_tol(0.1)\ns = sphere(1,rings=100)\nt = torus(3,1,rings=100)");
    assert!(w.is_empty(), "nothing was clamped: {w:?}");
    let w = warnings("s = sphere(1,rings=100)");
    assert!(w.iter().any(|w| w.contains("rings=100 clamped to 48")), "{w:?}");
}

#[test]
fn the_finest_sphere_fits_in_one_part_and_lists_have_a_face_limit() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "chord_tol(0.000000001)\ns = sphere(1)").expect("finest sphere");
    let faces = s.get_part("s").expect("part").faces.len();
    assert!((150_000..=200_000).contains(&faces), "{faces} faces");

    let mut s = Scene::new();
    s.max_faces_per_part = 1000;
    for list in ["[sphere(1, segs=32) for i in range(100)]", "[[sphere(1, segs=32) for i in range(10)] for j in range(10)]"] {
        let err = eval_script(&mut s, Dialect::Pipe, &format!("_x = {list}")).expect_err(list);
        assert!(err.to_string().contains("20000 faces"), "{err}");
    }
    // Lists that repeat a mesh the script holds anyway share it.
    eval_script(&mut s, Dialect::Pipe, "a = sphere(1, segs=32)\n_x = [a for i in range(100)]").expect("shared");
}

#[test]
fn a_curve_bend_cut_more_coarsely_than_asked_warns() {
    let warnings = |subdivs: usize| {
        let script = format!(
            "b = box(4,1,1) | deform(\"curve\", path=[(0,0,0),(2,0,1),(4,0,0)], axis=x, subdivs={subdivs})"
        );
        eval_script_typed(&mut Scene::new(), Dialect::Pipe, &script).expect("bend").warnings
    };
    assert!(warnings(16).is_empty(), "{:?}", warnings(16));
    assert!(warnings(64).iter().any(|w| w.contains("subdivs=64 clamped to 16")), "{:?}", warnings(64));
}

#[test]
fn issue_859_bevel_select_thread_major_length_and_cut_rot() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script_typed(
        &mut s,
        Dialect::Pipe,
        r#"
units("mm")
b_kw = box(90, 60, 32) | bevel(4, select="vertical")
b_pos = box(90, 60, 32) | bevel("vertical", 4)
bolt = thread(major=10, pitch=1.5, length=24)
base = box(90, 60, 32) | shell(3)
enclosure = base | cut(cyl(6, 12), at=[(0, -30, 14)], rot=(90, 0, 0))
"#,
    )
    .expect("eval issue 859 aliases");
    assert!(obs.ok, "obs not ok: {obs:?}");

    let v_kw = MeshInvariants::compute(s.get_part("b_kw").expect("b_kw")).volume;
    let v_pos = MeshInvariants::compute(s.get_part("b_pos").expect("b_pos")).volume;
    assert!(
        (v_kw - v_pos).abs() < 1e-6,
        "bevel(4, select=\"vertical\") vol {v_kw} != bevel(\"vertical\", 4) vol {v_pos}"
    );

    let bolt = s.get_part("bolt").expect("bolt");
    let bolt_inv = MeshInvariants::compute(bolt);
    assert!(
        bolt_inv.watertight && bolt_inv.non_manifold_edges == 0 && bolt_inv.boundary_edges == 0,
        "bolt invariants: {bolt_inv:?}"
    );
    let bolt_bb = bolt.aabb();
    let bolt_sz = bolt_bb.max - bolt_bb.min;
    assert!(
        (bolt_sz.x - 10.0).abs() < 0.25
            && (bolt_sz.y - 10.0).abs() < 0.25
            && (bolt_sz.z - 24.0).abs() < 0.1,
        "bolt size {bolt_sz:?} should match major=10, length=24"
    );

    let base_vol = MeshInvariants::compute(s.get_part("base").expect("base")).volume;
    let enc = s.get_part("enclosure").expect("enclosure");
    let enc_inv = MeshInvariants::compute(enc);
    assert!(
        enc_inv.watertight && enc_inv.non_manifold_edges == 0 && enc_inv.boundary_edges == 0,
        "enclosure invariants: {enc_inv:?}"
    );
    assert!(
        enc_inv.volume < base_vol - 50.0,
        "rotated cut should punch through front wall: enc={} vs base={}",
        enc_inv.volume,
        base_vol
    );
}
