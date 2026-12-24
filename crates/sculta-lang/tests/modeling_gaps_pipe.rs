//! End-to-end `Sculta-Pipe` tests for the 4 high-leverage core modeling additions:
//! 1. 2D Sketch Primitives + 2D Booleans (`rect2d`/`circle2d`/`slot2d`/`fillet2d`/`cut2d`/`offset2d` + `extrude2d`)
//! 2. Declarative `assert` Spatial & Kinematic Contracts (`grounded`, `connected`, `clearance`, `swing_clear`, `slide_clear`)
//! 3. Smooth SDF Booleans (`smooth_add`/`smooth_cut`/`smooth_intersect`)
//! 4. Topology-Preserving Mesh Healing (`repair()`)

use sculta_core::{MeshInvariants, Scene};
use sculta_lang::{eval_script, eval_script_typed, Dialect, LangError};

fn is_wt(inv: &MeshInvariants) -> bool {
    inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0
}

#[test]
fn test_pipe_2d_sketch_booleans_and_extrude_pipeline() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let script = r#"
units("mm")
plate = rect2d(60, 40)
  | fillet2d(6)
  | cut2d(slot2d(20, 8))
  | cut2d(circle2d(3, at=(-22, -12)))
  | cut2d(circle2d(3, at=(22, 12)))
  | extrude2d(0, 5)
  | mat("steel", color=(0.6, 0.7, 0.8), metallic=0.85, roughness=0.25)

assert grounded(plate, z=0)
assert connected(plate)
assert section_loops(plate, 2.5) == 4
assert size_x(plate) == 60
assert size_y(plate) == 40
assert size_z(plate) == 5
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, script).unwrap();
    assert!(obs.ok, "obs={}", obs.text);
    let m = s.get_part("plate").unwrap();
    let inv = MeshInvariants::compute(m);
    assert!(is_wt(&inv), "inv={inv:?}");
    assert!(inv.signed_volume.abs() > 8000.0 && inv.signed_volume.abs() < 12000.0);
}

#[test]
fn test_pipe_2d_functional_offset_chamfer_union_intersect() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let script = r#"
_a = rect2d(10, 10) | chamfer2d(1)
_b = ellipse2d(6, 3, at=(5, 0))
_u = union2d(_a, _b) | offset2d(1.5, join="round")
_h = regpoly2d(6, 2.0, at=(0, 0), rot=15)
part = extrude2d(cut2d(_u, _h), 0, 4)

_c = intersect2d(rect2d(8, 8, at=(-2, 0)), rect2d(8, 8, at=(2, 0)))
chip = _c | extrude2d(0, 2) | move(0, 0, 4)

assert connected()
assert size_z(chip) == 2
assert volume(chip) == 64
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, script).unwrap();
    assert!(obs.ok, "obs={}", obs.text);
    assert!(is_wt(&MeshInvariants::compute(s.get_part("part").unwrap())));
    assert!(is_wt(&MeshInvariants::compute(s.get_part("chip").unwrap())));
}

#[test]
fn test_pipe_declarative_assert_pass_and_fail_rollback() {
    let mut s = Scene::new();
    s.strict_manifold = true;

    // 1. Passing assembly with kinematic swing & slide contracts
    let ok_script = r#"
base = box(10, 10, 1, z0=0)
arm = box(4, 0.5, 0.5, at=(2, 0, 1.5))
post = box(1, 1, 3, at=(0, 6, 0), z0=0)
drawer = box(2, 2, 1, at=(0, -3, 1.5))

assert grounded(base, z=0)
assert clearance(arm, post) > 4.0
assert swing_clear(arm, post, origin=(0, 0, 1.5), axis=z, deg=90, steps=16, tol=2) > 1.0
assert slide_clear(drawer, post, dir=x, dist=4, steps=12) > 5.0
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, ok_script).unwrap();
    assert!(obs.ok, "obs={}", obs.text);
    assert_eq!(s.part_names().len(), 4);

    // 2. Failing clearance assert must return InvariantViolation with exact delta AND roll back
    let fail_script = r#"
blocker = box(1, 1, 3, at=(2, 2, 0), z0=0)
assert swing_clear(arm, blocker, origin=(0, 0, 1.5), axis=z, deg=90, steps=16) >= 0.01, "arm hits blocker"
"#;
    let err = eval_script_typed(&mut s, Dialect::Pipe, fail_script).unwrap_err();
    assert!(
        matches!(err, LangError::InvariantViolation { ref part, ref reason, .. } if part == "assert" && reason.contains("arm hits blocker") && reason.contains("delta=")),
        "unexpected error: {err:?}"
    );
    // Transactional rollback: `blocker` must NOT exist in the scene!
    assert!(
        s.get_part("blocker").is_err(),
        "failed assert did not roll back scene"
    );

    // 3. Intersecting clearance fails `>= 0`
    let overlap_err = eval_script_typed(
        &mut s,
        Dialect::Pipe,
        "a = box(2, 2, 2)\nb = box(2, 2, 2, at=(0.5, 0, 0))\nassert clearance(a, b) >= 0",
    )
    .unwrap_err();
    assert!(overlap_err.is_invariant_violation(), "err={overlap_err:?}");

    // 4. Disconnected scene fails `assert connected()`
    let disc_err = eval_script_typed(
        &mut s,
        Dialect::Pipe,
        "floating = box(1, 1, 1, at=(0, 0, 50))\nassert connected()",
    )
    .unwrap_err();
    assert!(disc_err.is_invariant_violation(), "err={disc_err:?}");
}

#[test]
fn test_pipe_smooth_sdf_booleans_and_repair() {
    let mut s = Scene::new();
    s.strict_manifold = true;

    let script = r#"
body = box(2, 2, 2)
  | mat("body", color=(0.8, 0.3, 0.2))
  | smooth_add(cyl(0.6, 3.4) | mat("boss", color=(0.2, 0.5, 0.8)), 0.3)

hollow = box(2, 2, 2) | scut(cyl(0.6, 3.0), 0.2)
lens = sphere(1.2) | smooth_intersect(sphere(1.2, at=(0.8, 0, 0)), 0.2)
healed = box(2, 2, 2) | repair()

assert volume(body) > 8.0
assert volume(hollow) < 8.0
assert volume(lens) > 0.5
assert volume(healed) == 8.0
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, script).unwrap();
    assert!(obs.ok, "obs={}", obs.text);
    for name in ["body", "hollow", "lens", "healed"] {
        let inv = MeshInvariants::compute(s.get_part(name).unwrap());
        assert!(is_wt(&inv), "{name} not watertight: {inv:?}");
    }
    assert!(
        obs.text.contains("repair(healed): WT=ok"),
        "obs={}",
        obs.text
    );
}

fn eval_ok(script: &str) -> Scene {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, script).expect("script");
    assert!(obs.ok, "{script}: {}", obs.text);
    s
}

#[test]
fn connected_counts_gaps_below_its_tolerance() {
    let pair = |gap: &str| format!("a = box(1,1,1)\nb = box(1,1,1,at=({gap},0,0))\n");
    eval_ok(&format!("{}assert connected(tol=0.1)", pair("1.05")));
    eval_ok(&format!("{}assert connected()", pair("1.00005")));
    for wrong in ["assert connected()", "assert connected(tol=0.01)"] {
        let mut s = Scene::new();
        let passed = eval_script(&mut s, Dialect::Pipe, &format!("{}{wrong}", pair("1.05"))).is_ok_and(|o| o.ok);
        assert!(!passed, "{wrong}");
    }
}

#[test]
fn offset2d_shrinks_the_holes_of_a_growing_shape() {
    let volume = |ops: &str| {
        let s = eval_ok(&format!("p = circle2d(10, segs=96) | cut2d(circle2d(4, segs=96)) | {ops} | extrude2d(0, 1)"));
        MeshInvariants::compute(s.get_part("p").unwrap()).volume
    };
    let ring = |outer: f64, inner: f64| std::f64::consts::PI * (outer * outer - inner * inner);
    assert!((volume("offset2d(1)") - ring(11.0, 3.0)).abs() < 1.5, "{}", volume("offset2d(1)"));
    assert!((volume("offset2d(-1)") - ring(9.0, 5.0)).abs() < 1.5, "{}", volume("offset2d(-1)"));
    // The hole closes.
    assert!((volume("offset2d(5)") - ring(15.0, 0.0)).abs() < 1.5, "{}", volume("offset2d(5)"));
}

#[test]
fn arc_tube_turns_in_place() {
    let s = eval_ok("t = arc_tube(center=(5,0,0), rx=1, r=0.1, rot=(0,0,90))\nu = arc_tube(center=(5,0,0), rx=1, r=0.1)");
    let turned = s.get_part("t").unwrap().aabb();
    let plain = s.get_part("u").unwrap().aabb();
    // The arc reaches 1.1 from its centre along x, and along y once turned.
    assert!((plain.max.x - 6.1).abs() < 0.02, "{plain:?}");
    assert!((turned.max.y - 1.1).abs() < 0.02 && (turned.max.x - 5.1).abs() < 0.02, "{turned:?}");
}

#[test]
fn a_compact_arc_turns_in_place() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Compact, "new t arc 5 0 0 1 1 0 180 0.1 rot 0 0 90").unwrap();
    let turned = s.get_part("t").unwrap().aabb();
    assert!((turned.max.y - 1.1).abs() < 0.02 && (turned.max.x - 5.1).abs() < 0.02, "{turned:?}");
}

#[test]
fn moved_instances_keep_exact_cylinders_in_step() {
    let s = eval_ok("_p = cyl(5,10)\npins = inst(_p, at=[(20,0,0),(40,0,0)])");
    let step = String::from_utf8(s.export_scene_bytes("step").unwrap()).unwrap();
    assert_eq!(step.matches("CYLINDRICAL_SURFACE").count(), 2);
}

#[test]
fn glb_export_keeps_two_bores_a_fit_apart() {
    let s = eval_ok("units(\"mm\")\na = pipe(100, 5, 10)\nb = pipe(100, 5.02, 10) | move(300, 0, 0)\nc = pipe(100, 5, 10) | move(600, 0, 0)");
    let glb = s.export_scene_bytes("glb").unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
    assert_eq!(json["meshes"].as_array().unwrap().len(), 2, "a and c share one mesh, b has its own");
}

fn part_volume(script: &str) -> f64 {
    let s = eval_ok(script);
    let inv = MeshInvariants::compute(s.get_part("p").expect("part p"));
    assert!(is_wt(&inv), "{script}");
    inv.volume
}

#[test]
fn rim_bevels_keep_other_bodies_and_reach_leaning_walls() {
    let two = eval_ok("p = box(1,1,2) | add(box(1,1,1), at=(3,0,0)) | bevel(top_rim, 0.1)");
    let size = two.get_part("p").unwrap().aabb().size();
    assert!((size.x - 4.0).abs() < 1e-9, "the second box is gone: {size:?}");
    let plain = part_volume("p = cone(2,1,3)");
    let bevelled = part_volume("p = cone(2,1,3) | bevel(top_rim, 0.2)");
    assert!(bevelled < plain - 0.05, "{bevelled} of {plain}");
}

#[test]
fn a_vertical_bevel_reaches_hole_corners() {
    let frame = "p = extrude2d([(0,0),(4,0),(4,4),(0,4)],0,1,holes=[[(1,1),(3,1),(3,3),(1,3)]])";
    // Four outer corners lose what the four hole corners gain.
    let volume = part_volume(&format!("{frame} | bevel(vertical, 0.2)"));
    assert!((volume - 12.0).abs() < 1e-6, "{volume}");
}

#[test]
fn repair_keeps_a_sealed_cavity() {
    let volume = part_volume("p = box(4,4,4) | cut(box(2,2,2)) | repair()");
    assert!((volume - 56.0).abs() < 1e-9, "{volume}");
}

#[test]
fn shallow_cuts_given_together_match_the_same_cuts_one_by_one() {
    let shaft = "p = cyl(6.25, 20) | rot(0,0,5.625)";
    let single = part_volume(&format!("{shaft} | cut(box(1,20,30), at=(6.72,0,0)) | cut(box(1,20,30), at=(-6.72,0,0))"));
    let together = part_volume(&format!("{shaft} | cut(box(1,20,30), at=[(6.72,0,0),(-6.72,0,0)])"));
    assert!((single - together).abs() < 1e-6, "{single} and {together}");
}

#[test]
fn rounded_hole_corners_and_a_bore_stay_exact() {
    let s = eval_ok("p = extrude2d([(0,0),(8,0),(8,4),(0,4)],0,1,holes=[[(1,1),(3,1),(3,3),(1,3)]]) | cut(cyl(0.5, 3, segs=12), at=(6,2,0.5)) | bevel(vertical, 0.2, segs=16)");
    let mesh = s.get_part("p").unwrap();
    let round: std::collections::HashSet<u32> = mesh
        .faces
        .iter()
        .filter_map(|f| f.surface)
        .filter(|r| matches!(mesh.surfaces[r.id as usize], sculta_core::analytic::AnalyticSurface::Cylinder { .. }))
        .map(|r| r.id)
        .collect();
    assert_eq!(round.len(), 9, "eight rounded corners and the bore");
}
