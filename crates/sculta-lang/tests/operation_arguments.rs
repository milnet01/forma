use sculta_core::ops::{bevel_edges, decimate_mesh};
use sculta_core::primitives::make_box;
use sculta_core::{EdgeSelector, Scene};
use sculta_lang::{eval_script, Dialect};

#[test]
fn invalid_mesh_arguments_report_the_parameter() {
    for (op, needle) in [
        ("bevel(all, -0.1)", "bevel: width"),
        ("bevel(all, width=0)", "bevel: width"),
        ("remesh(-1)", "remesh: voxel_size"),
        ("remesh(size=-1)", "remesh: voxel_size"),
        ("decimate(2)", "decimate: ratio"),
        ("lod(ratio=1.001)", "decimate: ratio"),
    ] {
        let script = format!("p = box(1,1,1) | {op}");
        let err = eval_script(&mut Scene::new(), Dialect::Pipe, &script).unwrap_err();
        assert!(err.contains(needle), "{op}: {err}");
    }
}

#[test]
fn mesh_arguments_allow_auto_sizing_and_valid_decimation_targets() {
    for op in [
        "remesh(0)",
        "decimate(1)",
        "decimate(0.01)",
        "decimate(faces=6)",
    ] {
        let script = format!("p = box(1,1,1) | {op}");
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let obs = eval_script(&mut scene, Dialect::Pipe, &script).unwrap();
        assert!(obs.ok, "{op}: {}", obs.text);
    }
}

#[test]
fn bevel_and_decimate_reject_non_finite_arguments_at_the_core_boundary() {
    let mesh = make_box(1.0, 1.0, 1.0, 1);
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(bevel_edges(&mesh, &EdgeSelector::All, value, 1, 2).is_err());
        assert!(decimate_mesh(&mesh, value, None, 2).is_err());
    }
}

#[test]
fn named_mesh_list_warns_that_it_is_not_a_part() {
    // #774, #777: a mesh list bound to a plain name makes no part, so say so.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, "posts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]").unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("'posts' holds a list of meshes") && w.contains("posts = union([...])"), "{w}");
    assert!(!w.contains("still in the scene"), "no earlier part to mention: {w}");

    // An earlier part under the same name is still exported; the warning says so.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, "posts = box(4, 5, 6)\nposts = [box(1, 1, 1), box(1, 1, 1, at=(3, 0, 0))]").unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("the earlier part 'posts' is still in the scene"), "{w}");

    // After del() there is no earlier part to mention; a flattened list is a part, so no warning.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, "posts = box(4, 5, 6)\ndel(\"posts\")\nposts = [box(1, 1, 1), box(1, 1, 1, at=(3, 0, 0))]\nb = [box(1, 1, 1), box(1, 1, 1, at=(3, 0, 0))] | flat()").unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("'posts' holds a list of meshes") && !w.contains("still in the scene"), "{w}");
    assert!(!w.contains("'b' holds"), "{w}");

    // Helpers and number lists stay silent.
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        "_posts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]\nxs = [1, 2]\nplate = box(5, 1, 0.2) | add(_posts)",
    )
    .unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn out_of_range_material_values_warn_when_clamped() {
    // #776: mat() and color() clamp to 0..1; a value outside it now says so.
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"a = box(1, 1, 1) | mat("orange", color=(255, 128, 0), metallic=3, roughness=-1, alpha=2, emissive=(5, 0, 0), transmission=2, ior=9, emissive_strength=-1)
b = box(1, 1, 1, at=(3, 0, 0)) | color(255, 0, 0, alpha=3)"#,
    )
    .unwrap();
    let w = obs.warnings.join(" | ");
    for needle in [
        "mat(): color=(255, 128, 0) clamped to (1, 1, 0) (supported range 0..1; divide 0-255 values by 255)",
        "emissive=(5, 0, 0) clamped to (1, 0, 0) (supported range 0..1; use emissive_strength= for a brighter glow)",
        "ior=9 clamped to 3",
        "emissive_strength=-1 clamped to 0",
        "color(): alpha=3 clamped to 1",
        "metallic=3 clamped to 1",
        "roughness=-1 clamped to 0",
        "alpha=2 clamped to 1",
        "emissive=(5, 0, 0) clamped to (1, 0, 0)",
        "transmission=2 clamped to 1",
        "color(): color=(255, 0, 0) clamped to (1, 0, 0)",
    ] {
        assert!(w.contains(needle), "missing {needle:?} in {w}");
    }

    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"a = box(1, 1, 1) | mat("o", color=(1, 0.5, -0.0, 1), metallic=1, roughness=0, emissive=(1, 1, 1), transmission=1, ior=3)
b = box(1, 1, 1, at=(3, 0, 0)) | color(0, 0, 1, alpha=1)"#,
    )
    .unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn text3d_built_in_font_warns_that_lowercase_becomes_capitals() {
    // #765: the built-in 5x7 font has capitals only, so "Hello" is drawn as HELLO.
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, r#"a = text3d("5 mm", height=10, depth=2)"#).unwrap();
    let w = obs.warnings.join(" | ");
    assert!(w.contains("text3d(): lowercase letters in \"5 mm\" are drawn as capitals"), "{w}");

    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, r#"a = text3d("HELLO 5", height=10, depth=2)"#).unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn out_of_range_vertex_colours_warn_when_clamped() {
    // vcolor() clamps each vertex colour to 0..1; a 0-255 value now says so, as mat() does.
    // A colour it ignores (shadow alpha, color= under a gradient) stays silent.
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"a = box(1, 1, 1) | vcolor((255, 128, 0))
b = box(1, 1, 1, at=(3, 0, 0)) | vcolor(low=(0, 0, 0, 2), high=(1, 1, 300), shadow=(-1, 0, 0), sun=(0, 0, 1))"#,
    )
    .unwrap();
    let w = obs.warnings.join(" | ");
    for needle in [
        "vcolor(): color=(255, 128, 0) clamped to (1, 1, 0) (supported range 0..1; divide 0-255 values by 255)",
        "low alpha=2 clamped to 1",
        "high=(1, 1, 300) clamped to (1, 1, 1) (supported range 0..1; divide 0-255 values by 255)",
        "shadow=(-1, 0, 0) clamped to (0, 0, 0) (supported range 0..1)",
    ] {
        assert!(w.contains(needle), "missing {needle:?} in {w}");
    }

    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"a = box(1, 1, 1) | vcolor(color=(1, 0.5, 0, 1))
b = box(1, 1, 1, at=(3, 0, 0)) | vcolor(low=(0, 0, 0), high=(1, 1, 1), shadow=(0, 0, 0.2, 5))
c = box(1, 1, 1, at=(6, 0, 0)) | bake_color(color=(255, 0, 0), low=(0, 0, 0), high=(1, 1, 1))"#,
    )
    .unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn extrude2d_names_a_hole_outside_its_outline() {
    // #775: this failed with cutter advice the script had no use for.
    let mut scene = Scene::new();
    let err = eval_script(
        &mut scene,
        Dialect::Pipe,
        "a = extrude2d([(0,0),(4,0),(4,4),(0,4)], 0, 1, holes=[[(5,5),(6,5),(6,6),(5,6)]])",
    )
    .unwrap_err();
    assert!(err.contains("extrude2d hole 0 is not inside the outline"), "{err}");
}

#[test]
fn issue_774_777_named_mesh_list_warns_and_notes_shadowed_part() {
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        "posts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]",
    )
    .unwrap();
    let w = obs.warnings.join(" | ");
    assert!(
        w.contains("'posts' holds a list of meshes") && w.contains("posts = union([...])"),
        "{w}"
    );
    assert!(!w.contains("earlier part"), "{w}");

    // Shadowing an existing scene part notes that the old part remains exported.
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        "posts = box(4, 5, 6, at=(30, 0, 0))\nposts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]",
    )
    .unwrap();
    let w = obs.warnings.join(" | ");
    assert!(
        w.contains("the earlier part 'posts' is still in the scene and will be exported"),
        "{w}"
    );

    // Underscore helper lists, numeric lists, and piped mesh lists stay silent.
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        "_posts = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(3)]\nxs = [1, 2]\nmerged = [box(1, 1, 1), box(1, 1, 1, at=(2, 0, 0))] | flat()\nplate = box(5, 1, 0.2) | add(_posts)",
    )
    .unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn issue_776_out_of_range_material_and_color_values_warn() {
    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"a = box(1, 1, 1) | mat("orange", color=(255, 128, 0), metallic=3, roughness=-1, alpha=2, emissive=(5, 0, 0), transmission=2, ior=5, emissive_strength=-1)
b = box(1, 1, 1, at=(3, 0, 0)) | color(255, 0, 0)
c = box(1, 1, 1, at=(6, 0, 0)) | vcolor(color=(255, 128, 0))"#,
    )
    .unwrap();
    let w = obs.warnings.join(" | ");
    for needle in [
        "color=(255, 128, 0) clamped to (1, 1, 0)",
        "divide 0-255 values by 255",
        "metallic=3 clamped to 1",
        "roughness=-1 clamped to 0",
        "alpha=2 clamped to 1",
        "emissive=(5, 0, 0) clamped to (1, 0, 0)",
        "emissive_strength=-1 clamped to 0",
        "transmission=2 clamped to 1",
        "ior=5 clamped to 3",
        "color(): color=(255, 0, 0) clamped to (1, 0, 0)",
        "vcolor(): color=(255, 128, 0) clamped to (1, 1, 0)",
    ] {
        assert!(w.contains(needle), "missing {needle:?} in {w}");
    }

    let mut scene = Scene::new();
    let obs = eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"a = box(1, 1, 1) | mat("o", color=(1, 0.5, 0), metallic=1, roughness=0, ior=1.5, emissive_strength=2)"#,
    )
    .unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn issue_765_text3d_warns_on_lowercase_and_stays_silent_on_uppercase() {
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, r#"a = text3d("5 mm", 10, 2)"#).unwrap();
    assert_eq!(obs.warnings.len(), 1, "{:?}", obs.warnings);
    assert!(
        obs.warnings[0].contains("lowercase letters in \"5 mm\" are drawn as capitals"),
        "{:?}",
        obs.warnings
    );

    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, r#"a = text3d("HELLO 5", 10, 2)"#).unwrap();
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
}

#[test]
fn issue_775_pipe_extrude2d_rejects_invalid_holes() {
    for (script, needle) in [
        (
            "a = extrude2d([(0,0),(4,0),(4,4),(0,4)], 0, 1, holes=[[(5,5),(6,5),(6,6),(5,6)]])",
            "hole 0 is not inside the outline",
        ),
        (
            "a = extrude2d([(0,0),(4,0),(4,4),(0,4)], 0, 1, holes=[[(0,1),(1,1),(1,2),(0,2)]])",
            "hole 0 touches the outline at (0, 1)",
        ),
        (
            "a = extrude2d([(0,0),(4,0),(4,4),(0,4)], 0, 1, holes=[[(1,1),(2.5,1),(2.5,2),(1,2)],[(2,1),(3,1),(3,2),(2,2)]])",
            "holes 0 and 1 overlap",
        ),
        (
            "a = [(0,0),(4,0),(4,4),(0,4)] | extrude2d(0, 1, holes=[[(5,5),(6,5),(6,6),(5,6)]])",
            "hole 0 is not inside the outline",
        ),
    ] {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let err = eval_script(&mut scene, Dialect::Pipe, script).unwrap_err();
        assert!(err.contains(needle), "{script} -> {err}");
    }
}

#[test]
fn extrude2d_holes_in_a_multi_loop_profile_are_cut_or_refused() {
    use sculta_core::invariants::MeshInvariants;
    // A 10x10 square with a 2x2 hole: 96 square units.
    for call in [
        "p = rect2d(10,10) | cut2d(rect2d(2,2))\na = extrude2d(p, 0, 1, holes=[HOLE])",
        "a = rect2d(10,10) | cut2d(rect2d(2,2)) | extrude2d(0, 1, holes=[HOLE])",
    ] {
        for (hole, volume) in [
            ("[(3,3),(4,3),(4,4),(3,4)]", 95.0),
            // Its first corner is also a corner of the outline.
            ("[(-5,-5),(-3,-4),(-4,-3)]", 94.5),
        ] {
            let script = call.replace("HOLE", hole);
            let mut scene = Scene::new();
            scene.strict_manifold = false;
            eval_script(&mut scene, Dialect::Pipe, &script).unwrap_or_else(|e| panic!("{script}: {e}"));
            let got = MeshInvariants::compute(scene.get_part("a").unwrap()).volume;
            assert!((got - volume).abs() < 1e-6, "{script}: volume {got}");
        }
        for (hole, needle) in [
            // The message must not number the profile's own cut-out as a second hole.
            ("[(0,-0.5),(4.5,-0.5),(4.5,0.5),(0,0.5)]", "holes (profile cut-out) and 0 overlap"),
            ("[(7,7),(8,7),(8,8),(7,8)]", "hole 0 is not inside the outline"),
            ("[(-2,-2),(2,-2),(2,2),(-2,2)]", "hole 0 has another hole or outline inside it"),
        ] {
            let script = call.replace("HOLE", hole);
            let err = eval_script(&mut Scene::new(), Dialect::Pipe, &script)
                .expect_err(&format!("{script} must be refused"));
            assert!(err.contains(needle), "{script}: {err}");
        }
    }
}

#[test]
fn extrude2d_hole_may_share_a_corner_with_a_cut_out_of_the_profile() {
    use sculta_core::invariants::MeshInvariants;
    let mut scene = Scene::new();
    scene.strict_manifold = false;
    // The cut-out's first corner is the shared one.
    let script = "a = extrude2d([[(-5,-5),(5,-5),(5,5),(-5,5)], [(1,1),(0,1),(0,0),(1,0)]], 0, 1, holes=[[(1,1),(3,1),(3,3),(1,3)]])";
    eval_script(&mut scene, Dialect::Pipe, script).unwrap();
    let volume = MeshInvariants::compute(scene.get_part("a").unwrap()).volume;
    assert!((volume - 95.0).abs() < 1e-6, "volume {volume}");
}

#[test]
fn issue_832_thin_tilted_sheets_add_cleanly_under_strict() {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    let script = r#"
def tri(p, q, r) = sheet([[p, q], [r, r]], t=0.02)
a1 = (0, 0, 6)
a2 = (4, -30, 7)
c2 = (34, -26, 15)
c1 = (30, 1, 15)
c1b = (29, 5, 16)
n0 = (25, 10, 5)
c4 = (59, 8, 15)
roof = add([tri(a1, a2, c2), tri(a1, c2, c1), tri(a1, c1b, n0), tri(n0, c1b, c4)])
"#;
    let obs = eval_script(&mut scene, Dialect::Pipe, script).expect("strict folded thin-sheet roof");
    assert!(!obs.boolean_approximate, "roof should join without perturbation");
    assert!(obs.warnings.is_empty(), "unexpected warnings: {:?}", obs.warnings);
    let roof = scene.get_part("roof").unwrap();
    let inv = sculta_core::invariants::MeshInvariants::compute(roof);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.genus == 0, "{inv:?}");
    assert!((inv.volume - 25.112).abs() < 0.05, "unexpected vol={}", inv.volume);
}
