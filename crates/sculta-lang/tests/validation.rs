//! Input validation of both dialects: nothing the user typed may be dropped silently.
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn pipe_err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(_) => panic!("expected an error for: {src}"),
        Err(e) => e,
    }
}

fn compact_err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Compact, src) {
        Ok(_) => panic!("expected an error for: {src}"),
        Err(e) => e,
    }
}

#[test]
fn pipe_rejects_extra_positional_arguments() {
    for src in [
        "p = box(1,1,1,1,1)",
        "p = sphere(1,2,3,4,5)",
        "p = torus(2,0.5,16,9)",
        "p = box(1,1,1) | move(1,2,3,4)",
        "p = box(1,1,1) | scale(1,1,1,5)",
        "p = box(1,1,1) | rot(1,2,3,4)",
        "p = box(1,1,1) | shell(0.1, true, 0.3)",
        "p = box(1,1,1) | inset(top, 0.1, 0.2, 0.3)",
        "p = box(1,1,1) | subsurf(1,false,3)",
        "p = box(1,1,1) | decimate(0.5, 3, 4)",
        "p = box(1,1,1) | cut(box(0.5,0.5,2), box(0.2,0.2,3))",
        "p = move(box(1,1,1), 1, 2, 3, 4)",
    ] {
        let e = pipe_err(src);
        assert!(e.contains("positional argument"), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
    // The message names the command and lists what it accepts.
    let e = pipe_err("p = box(1,1,1) | shell(0.1, true, 0.3)");
    assert!(e.contains("shell()") && e.contains("at most 2") && e.contains("open_top"), "{e}");
}

#[test]
fn pipe_deform_rejects_a_positional_argument_it_would_drop() {
    // deform's positional arguments fill mode, then that mode's parameters, in order. One whose
    // parameter was also given by keyword, or that filled none, used to be ignored: deform("curve",
    // path=p, "x") warped along z, and deform(mode="twist", "x", 90) twisted 45 degrees around z.
    // A misspelt mode has no parameters to check, so it still reports the mode.
    for (src, needle) in [
        (
            "p = box(2,0.4,0.4) | deform(\"curve\", path=[(0,0,0),(2,0,0)], \"x\")",
            "line 1: | deform(): parameter 'path' passed both positionally and by keyword (positional order: mode, path, axis)",
        ),
        ("p = box(2,0.4,0.4) | deform(\"curve\", [(0,0,0),(2,0,0)], \"x\", axis=\"y\")", "parameter 'axis' passed both positionally and by keyword (positional order: mode, path, axis)"),
        ("p = box(0.4,0.4,3) | deform(mode=\"twist\", \"x\", 90)", "parameter 'mode' passed both positionally and by keyword (positional order: mode, axis, angle)"),
        ("p = box(3,0.4,0.4) | deform(\"bend\", \"x\", axis=\"y\")", "parameter 'axis' passed both positionally and by keyword (positional order: mode, axis, angle)"),
        ("p = box(3,0.4,0.4) | deform(\"twist\", \"x\", 90, angle=45)", "parameter 'angle' passed both positionally and by keyword (positional order: mode, axis, angle)"),
        ("p = box(1,1,2) | deform(\"Taper\", \"z\", 1.0, factor=0.5)", "parameter 'factor' passed both positionally and by keyword (positional order: mode, axis, factor)"),
        (
            "c = [(-1,-1,-1),(1,-1,-1),(-1,1,-1),(1,1,-1),(-2,-2,1),(2,-2,1),(-2,2,1),(2,2,1)]\np = box(2,2,2) | deform(\"lattice\", c, corners=c)",
            "line 2: | deform(): parameter 'corners' passed both positionally and by keyword (positional order: mode, corners)",
        ),
        (
            "c = [(-1,-1,-1),(1,-1,-1),(-1,1,-1),(1,1,-1),(-2,-2,1),(2,-2,1),(-2,2,1),(2,2,1)]\np = box(2,2,2) | deform(\"lattice\", c, \"x\")",
            "line 2: | deform(): takes at most 2 positional argument(s) (mode, corners), got 3",
        ),
        (
            "b = box(2,0.4,0.4)\np = deform(b, \"curve\", path=[(0,0,0),(2,0,0)], \"x\")",
            "line 2: | deform(): parameter 'path' passed both positionally and by keyword (positional order: mode, path, axis)",
        ),
        ("p = box(3,0.4,0.4) | deform(\"twsit\", \"x\", 90, angle=45)", "deform(): deform: unknown mode 'twsit'"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains(needle), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn pipe_valid_deform_argument_forms_still_shape_the_part() {
    // Positional, keyword and mixed forms, in either order, read each argument once. A curve warp
    // of a bar along a straight path as long as the bar leaves its size as it was. Twisting a
    // 0.4 x 0.4 bar 90 degrees makes it 0.4*sqrt(2) across. A taper along x with factor 1 doubles
    // the far end of a 2 x 1 x 1 block. The lattice cage c widens the top of a 2-unit cube to 4 x 4.
    // No axis, angle or factor here is its default (z, 45, 0.5), so ignoring one changes the size.
    let d = 0.4 * 2f64.sqrt();
    for (src, want) in [
        ("p = box(2,0.4,0.4) | deform(\"curve\", [(0,0,0),(2,0,0)], \"x\")", [2.0, 0.4, 0.4]),
        ("p = box(2,0.4,0.4) | deform(\"curve\", path=[(0,0,0),(2,0,0)], axis=x)", [2.0, 0.4, 0.4]),
        ("p = box(2,0.4,0.4) | deform(\"curve\", axis=x, [(0,0,0),(2,0,0)])", [2.0, 0.4, 0.4]),
        ("p = deform(box(2,0.4,0.4), \"curve\", [(0,0,0),(2,0,0)], axis=\"x\")", [2.0, 0.4, 0.4]),
        ("p = box(3,0.4,0.4) | deform(\"twist\", \"x\", 90)", [3.0, d, d]),
        ("p = box(3,0.4,0.4) | deform(\"twist\", angle=90, \"x\")", [3.0, d, d]),
        ("p = box(3,0.4,0.4) | deform(mode=\"twist\", axis=\"x\", angle=90)", [3.0, d, d]),
        ("p = box(3,0.4,0.4) | deform(\"twist\", \"x\", 90, subdivs=4)", [3.0, d, d]),
        ("p = box(2,1,1) | deform(\"taper\", \"x\", 1.0)", [2.0, 2.0, 2.0]),
        ("p = box(2,1,1) | deform(\"Taper\", factor=1.0, \"x\")", [2.0, 2.0, 2.0]),
        ("c = [(-1,-1,-1),(1,-1,-1),(-1,1,-1),(1,1,-1),(-2,-2,1),(2,-2,1),(-2,2,1),(2,2,1)]\np = box(2,2,2) | deform(\"lattice\", c)", [4.0, 4.0, 2.0]),
        ("c = [(-1,-1,-1),(1,-1,-1),(-1,1,-1),(1,1,-1),(-2,-2,1),(2,-2,1),(-2,2,1),(2,2,1)]\np = box(2,2,2) | deform(mode=\"lattice\", corners=c)", [4.0, 4.0, 2.0]),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        if let Err(e) = eval_script(&mut s, Dialect::Pipe, src) {
            panic!("valid script rejected: {src} -> {e}");
        }
        let got = sculta_core::MeshInvariants::compute(s.get_part("p").unwrap()).size;
        assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-9), "{src} -> size {got:?}, want {want:?}");
    }
}

#[test]
fn pipe_rejects_a_second_expression_on_the_same_line() {
    for (src, tok) in [
        ("x = 5 [2]", "'['"),
        ("def p(a) = (a, 0, 1)\nz = p(30)[2]", "'['"),
        ("a = box(1,1,1) box(2,2,2)", "identifier 'box'"),
        ("box(1,1,1) sphere(1)", "identifier 'sphere'"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains("unexpected") && e.contains(tok) && e.contains("end of statement"), "{src:?} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
    let e = pipe_err("a = box(1,1,1)\nz = (1, 2, 3)[2]");
    assert!(e.starts_with("line 2:"), "{e}");

    // A newline or ';' still separates statements, and a rejected line rolls back.
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1); b = box(2,2,2)\nc = sphere(1)").unwrap();
    assert!(eval_script(&mut s, Dialect::Pipe, "d = box(1,1,1) [2]").is_err());
    assert_eq!(s.part_names(), vec!["a".to_string(), "b".to_string(), "c".to_string()]);
}

#[test]
fn pipe_rejects_duplicate_keyword_arguments() {
    for (src, key) in [
        ("p = box(sx=1, sx=2)", "sx"),
        (
            "p = box(1,1,1) | mat(\"m\", metallic=0.1, metallic=0.9)",
            "metallic",
        ),
    ] {
        let e = pipe_err(src);
        assert!(
            e.contains("duplicate keyword argument") && e.contains(key),
            "{src} -> {e}"
        );
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }

    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1)").unwrap();
    let e = eval_script(
        &mut s,
        Dialect::Pipe,
        "b = box(1,1,1) | mat(\"m\", metallic=0.1, metallic=0.9)",
    )
    .unwrap_err();
    assert!(e.contains("duplicate keyword argument 'metallic'"), "{e}");
    assert_eq!(s.part_names(), vec!["a".to_string()]);
}

#[test]
fn pipe_valid_forms_from_the_spec_evaluate() {
    for src in [
        "p = box(1,2,3)",
        "p = box(2)",
        "p = cyl(1,2,16)",
        "p = cyl(1,2,segs=6,axis=x)",
        "p = cone(1,0.5,2)",
        "p = sphere(1)",
        "p = torus(2,0.5)",
        "p = pipe(1,0.8,2)",
        "p = revolve([(0,0),(1,0),(0.5,1),(0,1)], segs=32)",
        "p = tube([(0,0,0),(1,0,0),(1,1,0)], r=0.08)",
        "p = extrude2d([(0,0),(1,0),(1,1),(0,1)], 0, 1)",
        "p = box(1,1,1) | move(1,2,3) | rot(0,0,45) | scale(2,2,2)",
        "p = box(1,1,1) | move((1,2,3))",
        "p = box(1,1,1) | shell(0.1, open_top=true)",
        "p = box(2,2,1) | inset(top, 0.2, depth=-0.2)",
        "p = box(2,2,1) | extrude(top, 0.5)",
        "p = box(1,1,1) | bevel(vertical, 0.1, segs=2)",
        "p = box(1,1,1) | mirror(x)",
        "p = box(1,1,1) | array(3, (2,0,0))",
        "p = box(1,1,1) | radial(4, r=2)",
        "p = box(1,1,1) | align(z, min, 0)",
        "p = box(2,2,2) | cut(cyl(0.5,3))",
        "p = cut(box(2,2,2), cyl(0.5,3))",
        "p = box(1,1,1) | subsurf(1)",
        "p = box(1,1,1) | mat(\"steel\", color=(0.5,0.5,0.5))",
        "p = box(1,1,1) | mat(\"steel\", metallic=0.9, roughness=0.4)",
        "p = text3d(\"AB-12\", height=0.5, depth=0.1)",
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        if let Err(e) = eval_script(&mut s, Dialect::Pipe, src) {
            panic!("valid script rejected: {src} -> {e}");
        }
    }
}

#[test]
fn pipe_mirror_and_align_reject_an_empty_axis() {
    // An empty string names no axis: mirror("") and align("", ...) fail rather than act on x and z,
    // just as mirror() and align() with no axis fail with "missing axis".
    for (src, needle) in [
        ("p = box(1,1,1) | mirror(\"\")", "line 1: | mirror(): invalid axis '' (use x, y, z)"),
        ("p = box(1,1,1) | mirror(axis=\"\", union=false)", "| mirror(): invalid axis ''"),
        ("p = mirror(box(1,1,1), \"\")", "| mirror(): invalid axis ''"),
        ("p = box(1,1,1) | align(\"\", min, 0)", "line 1: | align(): invalid axis '' (use x, y, z)"),
        ("p = box(1,1,1) | align(axis=\"\", mode=max, val=2)", "| align(): invalid axis ''"),
        ("p = box(1,1,1)\nq = align(p, \"\", center, 1)", "line 2: | align(): invalid axis ''"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains(needle), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn valid_mirror_and_align_axes_act_on_that_axis() {
    // A unit cube moved to (1,2,3) and mirrored with union reaches -1.5, -2.5 or -3.5 on the
    // mirrored axis only. Moved to (5,6,7), its lowest corner is (4.5,5.5,6.5), and align shifts
    // it along the named axis only. Axes take either case, and only their first letter counts.
    for (dialect, src, want) in [
        (Dialect::Pipe, "p = box(1,1,1) | move(1,2,3) | mirror(x)", [-1.5, 1.5, 2.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(1,2,3) | mirror(\"Y\")", [0.5, -2.5, 2.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(1,2,3) | mirror(axis=z)", [0.5, 1.5, -3.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(1,2,3) | mirror(\"xq\")", [-1.5, 1.5, 2.5]),
        (Dialect::Pipe, "p = mirror(move(box(1,1,1), 1, 2, 3), \"z\")", [0.5, 1.5, -3.5]),
        (Dialect::Compact, "new p box 1 1 1\nmov p 1 2 3\nmir p y", [0.5, -2.5, 2.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(5,6,7) | align(x, min, 0)", [0.0, 5.5, 6.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(5,6,7) | align(\"Y\", max, 1)", [4.5, 0.0, 6.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(5,6,7) | align(axis=z, mode=center, val=2)", [4.5, 5.5, 1.5]),
        (Dialect::Pipe, "p = box(1,1,1) | move(5,6,7) | align(\"zq\", min, 0)", [4.5, 5.5, 0.0]),
        (Dialect::Pipe, "p = align(move(box(1,1,1), 5, 6, 7), \"x\", max, -1)", [-2.0, 5.5, 6.5]),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        if let Err(e) = eval_script(&mut s, dialect, src) {
            panic!("valid script rejected: {src} -> {e}");
        }
        let got = sculta_core::MeshInvariants::compute(s.get_part("p").unwrap()).bbox_min;
        assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-9), "{src} -> bbox min {got:?}, want {want:?}");
    }
}

#[test]
fn pipe_unknown_names_get_a_suggestion_and_the_accepted_list() {
    let e = pipe_err("p = bx(1,1,1)");
    assert!(e.contains("unknown function 'bx'") && e.contains("did you mean 'box'") && e.contains("accepted:"), "{e}");
    let e = pipe_err("p = box(1,1,1) | bevell(all, 0.1)");
    assert!(e.contains("unknown pipeline op 'bevell'") && e.contains("did you mean 'bevel'"), "{e}");
    assert!(e.contains("accepted:") && e.contains("bevel") && e.lines().count() == 1, "{e}");
    let e = pipe_err("p = box(1,1,1, foo=3)");
    assert!(e.contains("box()") && e.contains("unknown keyword argument 'foo'") && e.contains("valid:"), "{e}");
    let e = pipe_err("p = box(\"a\",1,1)");
    assert!(e.contains("box()") && e.contains("expected number"), "{e}");
    let e = pipe_err("p = cyl(1)");
    assert!(e.contains("cyl()") && e.contains("missing argument 'h'"), "{e}");
}

#[test]
fn pipe_surfaces_kernel_refusals_by_operation_name() {
    assert!(pipe_err("p = text3d(\"A\u{e7}\", height=0.5, depth=0.1)").contains("text3d: unsupported character"));
    assert!(pipe_err("p = revolve([(0,0),(1,0),(-0.5,1),(0,1)])").contains("negative radius"));
    assert!(pipe_err("p = box(2,2,1) | inset(top, 5)").contains("does not fit"));
    assert!(pipe_err("p = box(2,2,1) | inset(top, 0)").contains("inset: amount"));
    assert!(pipe_err("p = box(2,2,1) | extrude(top, -2)").contains("extrude:"));
    assert!(pipe_err("p = tube([(0,0,0),(1,0,0),(0,0.05,0)], r=0.2)").contains("tube:"));
    assert!(pipe_err("p = box(2,2,2) | cut(box(3,3,3))").contains("empty result"));
}

#[test]
fn pipe_radial_rejects_an_axis_that_is_not_a_letter() {
    // radial(axis=) used to read any value that is not a string, and "", as z. A bare x, y or z
    // that names a variable or part is that value, so the message says what it got.
    for (src, needle) in [
        ("p = box(1,1,1) | radial(4, r=2, axis=5)", "line 1: | radial(): invalid axis: got 5, not x, y or z"),
        ("p = box(1,1,1) | pattern_radial(4, r=2, axis=(1,0,0))", "pattern_radial(): invalid axis: got a list"),
        ("p = box(1,1,1) | radial(4, r=2, axis=true)", "radial(): invalid axis: got true"),
        ("p = box(1,1,1) | radial(4, r=2, axis=\"\")", "radial(): invalid axis '' (use x, y, z)"),
        (
            "z = 2\np = box(1,1,1) | radial(4, r=2, axis=z)",
            "line 2: | radial(): invalid axis: got 2, not x, y or z (quote the axis if a variable or part has that name)",
        ),
        ("x = box(1,1,1)\np = box(1,1,1) | radial(4, r=2, axis=x)", "radial(): invalid axis: got a mesh"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains(needle), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn pipe_deform_rejects_an_axis_that_is_not_a_letter() {
    // deform(axis=) did the same. Its 2nd positional argument is the axis, so deform("bend", 60)
    // used to drop the 60 and bend 45 degrees around z.
    for (src, needle) in [
        ("p = box(0.4,0.4,3) | deform(\"bend\", axis=5, angle=60)", "line 1: | deform(): invalid axis: got 5, not x, y or z"),
        ("p = box(0.4,0.4,3) | deform(\"bend\", 60)", "deform(): invalid axis: got 60"),
        ("p = box(0.4,0.4,3) | deform(\"twist\", axis=(1,0,0))", "deform(): invalid axis: got a list"),
        ("p = box(0.4,0.4,3) | deform(\"taper\", axis=\"\")", "deform(): invalid axis '' (use x, y, z)"),
        ("x = 1\np = box(0.4,0.4,3) | deform(\"bend\", axis=x)", "line 2: | deform(): invalid axis: got 1, not x, y or z"),
        ("p = box(2,0.4,0.4) | deform(\"curve\", path=[(0,0,0),(2,0,0)], axis=5)", "deform(): invalid axis: got 5"),
        ("p = box(2,0.4,0.4) | deform(\"curve\", [(0,0,0),(2,0,0)], true)", "deform(): invalid axis: got true"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains(needle), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn pipe_deform_rejects_an_unknown_axis_letter() {
    // radial, mirror and align already refused a letter other than x, y or z; deform bent,
    // twisted, tapered and warped along z instead.
    for src in [
        "p = box(0.4,0.4,3) | deform(\"bend\", axis=\"q\", angle=60)",
        "p = box(0.4,0.4,3) | deform(\"twist\", \"q\", 90)",
        "p = box(0.4,0.4,3) | deform(\"taper\", axis=\"q\", factor=-0.5)",
        "p = box(2,0.4,0.4) | deform(\"curve\", [(0,0,0),(2,0,0)], \"q\")",
        "p = box(2,0.4,0.4) | deform(\"curve\", path=[(0,0,0),(2,0,0)], axis=\"q\")",
    ] {
        let e = pipe_err(src);
        assert!(e.contains("line 1: | deform(): invalid deform axis 'q' (use x, y, z)"), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn valid_radial_and_deform_axes_still_orient_the_part() {
    // radial(4, r=2) of a unit cube spans 5 x 5 across its axis and 1 along it. Twisting a
    // 0.4 x 0.4 bar 90 degrees turns its ends 45 degrees each way, so it is 0.4*sqrt(2) across
    // and keeps its length. A curve warp of such a bar along a straight path as long as the bar
    // leaves its size as it was. Axes take either case and, as in mirror and align, only their
    // first letter counts.
    let d = 0.4 * 2f64.sqrt();
    for (src, want) in [
        ("p = box(1,1,1) | radial(4, r=2)", [5.0, 5.0, 1.0]),
        ("p = box(1,1,1) | radial(4, r=2, axis=x)", [1.0, 5.0, 5.0]),
        ("p = box(1,1,1) | radial(4, r=2, axis=\"Y\")", [5.0, 1.0, 5.0]),
        ("p = box(1,1,1) | pattern_radial(4, 2, axis=\"xq\")", [1.0, 5.0, 5.0]),
        ("p = box(0.4,0.4,3) | deform(\"twist\", angle=90)", [d, d, 3.0]),
        ("p = box(3,0.4,0.4) | deform(\"twist\", axis=x, angle=90)", [3.0, d, d]),
        ("p = box(0.4,3,0.4) | deform(\"twist\", \"Y\", 90)", [d, 3.0, d]),
        ("p = box(3,0.4,0.4) | deform(\"twist\", axis=\"xq\", angle=90)", [3.0, d, d]),
        ("p = box(2,0.4,0.4) | deform(\"curve\", [(0,0,0),(2,0,0)], \"x\")", [2.0, 0.4, 0.4]),
        ("p = box(0.4,2,0.4) | deform(\"curve\", path=[(0,0,0),(0,2,0)], axis=y)", [0.4, 2.0, 0.4]),
        ("p = box(0.4,0.4,2) | deform(\"curve\", path=[(0,0,0),(0,0,2)])", [0.4, 0.4, 2.0]),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        if let Err(e) = eval_script(&mut s, Dialect::Pipe, src) {
            panic!("valid script rejected: {src} -> {e}");
        }
        let got = sculta_core::MeshInvariants::compute(s.get_part("p").unwrap()).size;
        assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-9), "{src} -> size {got:?}, want {want:?}");
    }
}

#[test]
fn compact_rejects_trailing_tokens_and_bad_enums() {
    for (src, needle) in [
        ("new a box 1 1 1\nmov a 1 2 3 4", "mov: unexpected trailing token '4'"),
        ("new a box 1 1 1\nscl a 1 2 3 4", "scl: unexpected trailing token"),
        ("new a box 1 1 1\nshl a 0.1 open extra", "shl: unexpected trailing token 'extra'"),
        ("new a box 1 1 1\nshl a 0.1 opn", "shl: expected open or closed"),
        ("new a box 1 1 1\nins a top 0.1 0.1 9", "ins: unexpected trailing token"),
        ("new a box 1 1 1\nsubdiv a 1 2", "subdiv: unexpected trailing token"),
        ("new a box 1 1 1\nsubdiv a -1", "subdiv: n must be a whole number"),
        ("new a box 1 1 1\nbev a all 0.1 2.5", "bev: segs must be a whole number"),
        ("new a box 1 1 1\nmir a xyz", "mir: invalid axis 'xyz'"),
        ("new a box 1 1 1\nmir a x y", "mir: unexpected trailing token"),
        ("new a box 1 1 1\nz0 a 1 2", "z0: unexpected trailing token"),
        ("new a box 1 1 1\nundo now", "undo: unexpected trailing token"),
        ("new a box 1 1 1 9", "unexpected trailing token '9'"),
        ("frob a 1", "unknown command 'frob' (accepted:"),
        ("new a bx 1 1 1", "unknown primitive 'bx'"),
    ] {
        let e = compact_err(src);
        assert!(e.contains(needle), "{src:?} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Compact, "new a box 2 2 1\nmov a 1 2 3\nshl a 0.1 closed\nmir a x").unwrap();
}

#[test]
fn pipe_rejects_an_axis_other_than_x_y_z() {
    // cyl/cone/pipe reject any axis but x, y or z, as mirror("q") and align("q", ...) do, instead of
    // building the part along z. A bare x, y or z that names a variable or part is that value, so
    // the message says what it got and to quote the axis.
    for (src, needle) in [
        ("p = cyl(0.5, 2, axis=\"q\")", "line 1: cyl(): invalid axis 'q' (use x, y, z)"),
        ("p = cyl(0.5, 2, axis=\"xx\")", "cyl(): invalid axis 'xx'"),
        ("p = cyl(0.5, 2, 32, \"Q\")", "cyl(): invalid axis 'Q'"),
        ("p = cyl(0.5, 2, axis=5)", "cyl(): invalid axis: got 5, not x, y or z"),
        (
            "x = 2\np = cyl(0.5, 2, axis=x)",
            "line 2: cyl(): invalid axis: got 2, not x, y or z (quote the axis if a variable or part has that name)",
        ),
        ("z = box(1)\np = cyl(0.5, 2, axis=z)", "line 2: cyl(): invalid axis: got a mesh, not x, y or z"),
        ("p = cyl(0.5, 2, axis=(1,0,0))", "cyl(): invalid axis: got a list, not x, y or z"),
        ("p = cone(0.5, 0.25, 2, axis=\"q\")", "cone(): invalid axis 'q'"),
        ("p = pipe(0.5, 0.25, 2, axis=\"q\")", "pipe(): invalid axis 'q'"),
        ("p = pipe(0.5, 0.25, 2, 32, \"q\")", "pipe(): invalid axis 'q'"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains(needle), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn compact_rejects_an_axis_other_than_x_y_z() {
    // `ax` takes x, y or z (any case) like the inline axis token; any other token or a missing
    // value is an error instead of a part left on z.
    for (src, needle) in [
        ("new a cyl 0.5 2 ax q", "line 1: ax: invalid axis 'q' (usage: ax x|y|z)"),
        ("new a cyl 0.5 2 ax xq", "ax: invalid axis 'xq'"),
        ("new a box 2 2 2\nsub a cyl 0.3 3 ax q", "line 2: ax: invalid axis 'q'"),
        ("new a cyl 0.5 2 ax", "line 1: ax requires x|y|z"),
    ] {
        let e = compact_err(src);
        assert!(e.contains(needle), "{src:?} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn valid_primitive_axes_orient_the_part() {
    // cyl(0.5, 2) is 1 x 1 x 2 along z; axis x lays it along x and axis y along y, in any case.
    // cone's 4th positional argument is segs, not an axis.
    for (dialect, src, want) in [
        (Dialect::Pipe, "p = cyl(0.5, 2)", [1.0, 1.0, 2.0]),
        (Dialect::Pipe, "p = cyl(0.5, 2, axis=z)", [1.0, 1.0, 2.0]),
        (Dialect::Pipe, "p = cyl(0.5, 2, axis=x)", [2.0, 1.0, 1.0]),
        (Dialect::Pipe, "p = cyl(0.5, 2, axis=\"X\")", [2.0, 1.0, 1.0]),
        (Dialect::Pipe, "p = cyl(0.5, 2, 32, \"y\")", [1.0, 2.0, 1.0]),
        (Dialect::Pipe, "p = cone(0.5, 0.25, 2, 16)", [1.0, 1.0, 2.0]),
        (Dialect::Pipe, "p = cone(0.5, 0.25, 2, axis=y)", [1.0, 2.0, 1.0]),
        (Dialect::Pipe, "p = pipe(0.5, 0.25, 2, 32, \"x\")", [2.0, 1.0, 1.0]),
        (Dialect::Compact, "new p cyl 0.5 2 ax x", [2.0, 1.0, 1.0]),
        (Dialect::Compact, "new p cyl 0.5 2 ax Y", [1.0, 2.0, 1.0]),
        (Dialect::Compact, "new p cyl 0.5 2 x", [2.0, 1.0, 1.0]),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        if let Err(e) = eval_script(&mut s, dialect, src) {
            panic!("valid script rejected: {src} -> {e}");
        }
        let got = sculta_core::MeshInvariants::compute(s.get_part("p").unwrap()).size;
        assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-9), "{src} -> size {got:?}, want {want:?}");
    }
}

#[test]
fn pipe_rejects_duplicate_loft_elevations() {
    let e = pipe_err(
        "p = loft([(0,[(-1,-1),(1,-1),(1,1),(-1,1)]),(1,[(-1,-1),(1,-1),(1,1),(-1,1)]),(1,[(-1,-1),(1,-1),(1,1),(-1,1)])])",
    );
    assert!(
        e.contains("distinct section elevations") && e.contains("z=1 is repeated"),
        "{e}"
    );
    assert!(e.lines().count() == 1, "one-line message expected: {e}");
}

#[test]
fn pipe_count_arguments_must_be_whole_and_non_negative() {
    for src in [
        "p = cyl(1,1,segs=-5)",
        "p = cyl(1,1,segs=12.5)",
        "p = cyl(1,1,12.5)",
        "p = box(1,1,1) | subsurf(-1)",
        "p = box(1,1,1) | subsurf(1.5)",
        "p = box(1,1,1) | array(2.5,(2,0,0))",
        "p = box(1,1,1) | radial(-2)",
        "p = box(1,1,1) | bevel(vertical, 0.1, segs=-3)",
        "p = box(1,1,1) | bevel(vertical, 0.1, segs=2.5)",
    ] {
        let e = pipe_err(src);
        assert!(e.contains("whole numbers"), "{src} -> {e}");
    }
}

#[test]
fn pipe_spec_kwargs_extrude2d_z0_and_readable_syntax_errors() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    // SPEC_PIPE short kwarg aliases must evaluate cleanly.
    eval_script(
        &mut s,
        Dialect::Pipe,
        "b = thread(r0=0.3, r1=0.4, pitch=0.15, turns=4)\nsection(p=b, z=0.0)\ndel(tag=\"b\")",
    )
    .unwrap();
    assert!(s.part_names().is_empty());

    // extrude2d(z0=..., z1=...) respects extrusion bounds without double-shifting Z.
    eval_script(
        &mut s,
        Dialect::Pipe,
        "e = extrude2d([(0,0),(1,0),(1,1),(0,1)], z0=5, z1=2)",
    )
    .unwrap();
    let bb = s.get_part("e").unwrap().aabb();
    assert!((bb.min.z - 2.0).abs() < 1e-9 && (bb.max.z - 5.0).abs() < 1e-9, "bbox={bb:?}");

    // Parser syntax errors use readable token descriptions, not internal enum names.
    let err = pipe_err("a = box(1, 1");
    assert!(err.contains("expected ')'") && err.contains("end of input"), "err={err}");
}

#[test]
fn pipe_rejects_non_finite_numbers_where_they_are_written() {
    // `1e999` overflows f64 to inf, and so does `deg()` of a huge value. Strict mode let that reach
    // a material colour (a bare `inf` in the GLB JSON, which no loader can parse) and only caught it
    // in vertices later, as an opaque `NaN=8` invariant failure.
    for (src, needle) in [
        ("x = 1e999", "line 1: non-finite number '1e999'"),
        ("p = box(1,1,1) | color(1e999, 0, 0)", "line 1: non-finite number '1e999'"),
        ("p = box(1,1,1) | move(1e999, 0, 0)", "line 1: non-finite number '1e999'"),
        ("p = box(1,1,1) | color(deg(1e308), 0, 0)", "deg: non-finite"),
    ] {
        let e = pipe_err(src);
        assert!(e.contains(needle), "{src} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn compact_rejects_non_finite_numbers_and_shorthand_operands() {
    // `inf`, `nan` and `1e999` all parse as f64, and `1/inf` used to become a silent 0.
    for (src, needle) in [
        ("new a box 1 1 1\nmov a inf 0 0", "line 2: non-finite number 'inf'"),
        ("new a box 1 1 1\nmov a nan 0 0", "line 2: non-finite number 'nan'"),
        ("new a box 1 1 1\nmov a 1e999 0 0", "line 2: non-finite number '1e999'"),
        ("new a box 1 1 1\nmov a 1/inf 0 0", "line 2: non-finite number '1/inf'"),
        ("new a box 1 1 1 @ 1/0 0 0", "line 1: non-finite number '1/0'"),
        ("new a box 1 1 1 @ 0*inf 0 0", "line 1: non-finite number '0*inf'"),
    ] {
        let e = compact_err(src);
        assert!(e.contains(needle), "{src:?} -> {e}");
        assert!(e.lines().count() == 1, "one-line message expected: {e}");
    }
}

#[test]
fn finite_numbers_still_parse_in_every_notation() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, "p = box(1e0, 1.5e-1, 2E+0) | move(deg(1), 0, 0)").unwrap();
    let inv = sculta_core::MeshInvariants::compute(s.get_part("p").unwrap());
    assert!((inv.volume - 0.3).abs() < 1e-9, "1 x 0.15 x 2 box, got vol={}", inv.volume);
    assert!((inv.bbox_min[0] - 56.795_779_5).abs() < 1e-6, "moved by deg(1), got x={}", inv.bbox_min[0]);

    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Compact, "new a box 1e0 2/4 3*0.5").unwrap();
    let inv = sculta_core::MeshInvariants::compute(s.get_part("a").unwrap());
    assert!((inv.volume - 0.75).abs() < 1e-9, "1 x 0.5 x 1.5 box, got vol={}", inv.volume);
}

#[test]
fn pipe_vcolor_and_bake_color_export_glb_color0() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(
        &mut s,
        Dialect::Pipe,
        "rock = sphere(1.0) | vcolor(low=(0.2,0.25,0.3), high=(0.7,0.75,0.8), sun=(0.4,-0.5,0.8), steps=3, ao=0.3)\n\
         cap = box(1,1,1) | bake_color((0.9,0.4,0.2), faces=\"top\")",
    )
    .expect("vcolor & bake_color in pipe");
    assert!(s.get_invariants("rock").expect("rock inv").watertight);
    let rock = s.get_part("rock").expect("rock");
    assert!(rock.faces.iter().all(|f| f.colors.len() == f.verts.len()));

    let err = pipe_err("p = box(1,1,1) | vcolor(low=(0.1,0.2,0.3))");
    assert!(err.contains("both low= and high="), "{err}");
    let err = pipe_err("p = box(1,1,1) | vcolor(steps=1)");
    assert!(err.contains("steps must be 0"), "{err}");
}

#[test]
fn pipe_text3d_custom_font_via_asset_and_strict_mode() {
    // Minimal valid TrueType font with glyph 'П' (U+041F) and 'O' (U+004F, with inner hole).
    let mut glyf = Vec::<u8>::new();
    let mut loca_offsets = vec![0u32]; // glyph 0 = .notdef

    let push_glyph = |glyf: &mut Vec<u8>, loca: &mut Vec<u32>, contours: &[&[(i16, i16)]]| {
        loca.push(glyf.len() as u32);
        let (mut xmin, mut ymin, mut xmax, mut ymax) = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
        for c in contours {
            for &(x, y) in *c {
                xmin = xmin.min(x);
                ymin = ymin.min(y);
                xmax = xmax.max(x);
                ymax = ymax.max(y);
            }
        }
        glyf.extend_from_slice(&(contours.len() as i16).to_be_bytes());
        glyf.extend_from_slice(&xmin.to_be_bytes());
        glyf.extend_from_slice(&ymin.to_be_bytes());
        glyf.extend_from_slice(&xmax.to_be_bytes());
        glyf.extend_from_slice(&ymax.to_be_bytes());
        let mut end = -1i32;
        for c in contours {
            end += c.len() as i32;
            glyf.extend_from_slice(&(end as u16).to_be_bytes());
        }
        glyf.extend_from_slice(&0u16.to_be_bytes()); // instructionLength
        for c in contours {
            for _ in *c {
                glyf.push(0x01); // on-curve
            }
        }
        let mut px = 0i16;
        for c in contours {
            for &(x, _) in *c {
                glyf.extend_from_slice(&(x - px).to_be_bytes());
                px = x;
            }
        }
        let mut py = 0i16;
        for c in contours {
            for &(_, y) in *c {
                glyf.extend_from_slice(&(y - py).to_be_bytes());
                py = y;
            }
        }
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    };

    // Glyph 1: 'O' (outer + inner hole)
    push_glyph(
        &mut glyf,
        &mut loca_offsets,
        &[
            &[(80, 0), (80, 700), (620, 700), (620, 0)],
            &[(200, 120), (500, 120), (500, 580), (200, 580)],
        ],
    );
    // Glyph 2: 'П' (U+041F)
    push_glyph(
        &mut glyf,
        &mut loca_offsets,
        &[&[
            (80, 0),
            (80, 700),
            (620, 700),
            (620, 0),
            (500, 0),
            (500, 580),
            (200, 580),
            (200, 0),
        ]],
    );
    loca_offsets.push(glyf.len() as u32);

    let mut loca = Vec::new();
    for o in &loca_offsets {
        loca.extend_from_slice(&o.to_be_bytes());
    }
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[40..42].copy_from_slice(&1000i16.to_be_bytes());
    head[42..44].copy_from_slice(&1000i16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[34..36].copy_from_slice(&3u16.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&3u16.to_be_bytes());

    let mut hmtx = Vec::new();
    for adv in [500u16, 700, 700] {
        hmtx.extend_from_slice(&adv.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
    }

    let entries: [(u16, u16); 2] = [(b'O' as u16, 1), ('П' as u16, 2)];
    let seg_count = 3u16;
    let mut fmt4 = Vec::new();
    fmt4.extend_from_slice(&4u16.to_be_bytes());
    let len_pos = fmt4.len();
    fmt4.extend_from_slice(&0u16.to_be_bytes());
    fmt4.extend_from_slice(&0u16.to_be_bytes());
    fmt4.extend_from_slice(&(seg_count * 2).to_be_bytes());
    fmt4.extend_from_slice(&2u16.to_be_bytes());
    fmt4.extend_from_slice(&0u16.to_be_bytes());
    fmt4.extend_from_slice(&0u16.to_be_bytes());
    for &(cp, _) in &entries {
        fmt4.extend_from_slice(&cp.to_be_bytes());
    }
    fmt4.extend_from_slice(&0xFFFFu16.to_be_bytes());
    fmt4.extend_from_slice(&0u16.to_be_bytes());
    for &(cp, _) in &entries {
        fmt4.extend_from_slice(&cp.to_be_bytes());
    }
    fmt4.extend_from_slice(&0xFFFFu16.to_be_bytes());
    for &(cp, gid) in &entries {
        fmt4.extend_from_slice(&(gid.wrapping_sub(cp) as i16).to_be_bytes());
    }
    fmt4.extend_from_slice(&1i16.to_be_bytes());
    for _ in 0..seg_count {
        fmt4.extend_from_slice(&0u16.to_be_bytes());
    }
    let fmt4_len = fmt4.len() as u16;
    fmt4[len_pos..len_pos + 2].copy_from_slice(&fmt4_len.to_be_bytes());

    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());
    cmap.extend_from_slice(&fmt4);

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
    ];
    tables.sort_by_key(|(t, _)| *t);

    let mut font_bytes = Vec::new();
    font_bytes.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    font_bytes.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    font_bytes.extend_from_slice(&64u16.to_be_bytes());
    font_bytes.extend_from_slice(&2u16.to_be_bytes());
    font_bytes.extend_from_slice(&48u16.to_be_bytes());
    let mut off = (12 + 16 * tables.len()) as u32;
    for (tag, data) in &tables {
        font_bytes.extend_from_slice(tag);
        font_bytes.extend_from_slice(&0u32.to_be_bytes());
        font_bytes.extend_from_slice(&off.to_be_bytes());
        font_bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        off += ((data.len() + 3) & !3) as u32;
    }
    for (_, data) in &tables {
        font_bytes.extend_from_slice(data);
        while font_bytes.len() % 4 != 0 {
            font_bytes.push(0);
        }
    }

    let mut s = Scene::new();
    s.strict_manifold = true;
    s.allow_fs_import = false;
    s.insert_asset("demo.ttf", font_bytes);

    eval_script(
        &mut s,
        Dialect::Pipe,
        "a = text3d(\"ПO\", height=0.5, depth=0.1, font=\"demo.ttf\")\nb = text(\"O\", 0.5, 0.1, \"demo.ttf\")",
    )
    .expect("custom font text3d in pipe");
    assert!(s.get_invariants("a").expect("a inv").watertight);
    assert!(s.get_invariants("b").expect("b inv").watertight);

    let err = eval_script(
        &mut s,
        Dialect::Pipe,
        "c = text3d(\"O\", height=0.5, depth=0.1, font=\"missing.ttf\")",
    )
    .unwrap_err();
    assert!(err.contains("filesystem import disabled"), "{err}");
}
