use crate::parse::{parse, Value};
use crate::{build, compile_with, render};

fn px(img: &crate::output::Images, u: f32, v: f32) -> [f32; 3] {
    let r = img.res as usize;
    img.base[((v * r as f32) as usize).min(r - 1) * r + ((u * r as f32) as usize).min(r - 1)]
}

#[test]
fn eval_hex_named_colors() {
    // hex = byte/255, no gamma, like rgb()
    let img = render(&build("base = #808080", 1).unwrap(), 16, 1);
    assert!((px(&img, 0.5, 0.5)[0] * 255.0 - 128.0).abs() < 1e-3);
    let img = render(&build("base = mix(#000, rouge, 1)", 1).unwrap(), 16, 1);
    assert!(px(&img, 0.5, 0.5)[0] > 0.7 && px(&img, 0.5, 0.5)[1] < 0.1);
    // a variable of the same name wins over the named colour
    let img = render(&build("blanc = 0.25\nbase = rgb(blanc)", 1).unwrap(), 16, 1);
    assert!((px(&img, 0.5, 0.5)[0] - 0.25).abs() < 1e-6);
}

#[test]
fn eval_typed_param_overrides() {
    let p = parse("param t = #000000\nparam l = \"8\"\nparam u = 0.5\nbase = t * u").unwrap();
    let s = |v: &str| Value::Str(v.to_string());
    let set = vec![("t".to_string(), s("#ff0000")), ("u".to_string(), s("1"))];
    let img = render(&compile_with(&p, 1, &set).unwrap(), 16, 1);
    assert_eq!(px(&img, 0.5, 0.5), [1.0, 0.0, 0.0]);
    let set = vec![
        ("t".to_string(), s("vert")),
        ("l".to_string(), Value::Num(17.0)),
    ];
    assert!(compile_with(&p, 1, &set).is_ok());
    let e = compile_with(&p, 1, &[("t".to_string(), s("pomme"))])
        .err()
        .unwrap();
    assert!(e.msg.contains("expected a colour"), "{e}");
    assert!(compile_with(&p, 1, &[("x".to_string(), s("1"))]).is_err());
    // a string outside text() is rejected with a clear message
    let e = build("param l = \"8\"\nbase = rgb(l)", 1).err().unwrap();
    assert!(e.msg.contains("is a string"), "{e}");
}

#[test]
fn eval_sel_mod() {
    let c = build("base = sel(uv.x*3, #ff0000, #00ff00, #0000ff)", 1).unwrap();
    let img = render(&c, 30, 1);
    assert_eq!(px(&img, 0.1, 0.5), [1.0, 0.0, 0.0]);
    assert_eq!(px(&img, 0.5, 0.5), [0.0, 1.0, 0.0]);
    assert_eq!(px(&img, 0.9, 0.5), [0.0, 0.0, 1.0]);
    // out-of-range index: clamped to 0..n; float broadcast to a colour
    let img = render(&build("base = sel(7, #ff0000, 0.25)", 1).unwrap(), 8, 1);
    assert_eq!(px(&img, 0.5, 0.5), [0.25; 3]);
    let img = render(&build("base = sel(-2, 0.75, 0.25)", 1).unwrap(), 8, 1);
    assert_eq!(px(&img, 0.5, 0.5), [0.75; 3]);
    let img = render(
        &build("base = rgb(mod(7, 3) / 4 + mod(-1, 4) / 8)", 1).unwrap(),
        8,
        1,
    );
    assert!((px(&img, 0.5, 0.5)[0] - 0.625).abs() < 1e-6);
}

#[test]
fn eval_text_mask() {
    // centred "1": stem at x = 3.2 on an advance of 4, cap = 0.6 uv
    let c = build("base = rgb(text(\"1\", size=0.6))", 1).unwrap();
    let img = render(&c, 128, 1);
    let stem = 0.5 + (3.2 - 2.0) / 12.0 * 0.6;
    assert!(px(&img, stem, 0.5)[0] > 0.99);
    assert!(px(&img, stem, 0.3)[0] > 0.99);
    assert_eq!(px(&img, 0.9, 0.5)[0], 0.0);
    assert_eq!(px(&img, 0.5, 0.05)[0], 0.0);
    assert_eq!(px(&img, stem + 0.1, 0.5)[0], 0.0);
    // string param and constant number give the same mask as the literal string
    let a = render(
        &build("param l = \"17\"\nbase = rgb(text(l, size=0.4))", 1).unwrap(),
        64,
        1,
    );
    let b = render(&build("base = rgb(text(17, size=0.4))", 1).unwrap(), 64, 1);
    // per-pixel (non-constant) number: same render
    let d = render(
        &build("base = rgb(text(17 + floor(uv.x), size=0.4))", 1).unwrap(),
        64,
        1,
    );
    assert_eq!(a.base, b.base);
    assert_eq!(a.base, d.base);
    assert!(a.base.iter().any(|p| p[0] > 0.99));
    // rot=90: the text is rotated, the image changes but keeps the same amount of ink
    let r = render(
        &build("base = rgb(text(17, size=0.4, rot=90))", 1).unwrap(),
        64,
        1,
    );
    let ink = |i: &crate::output::Images| i.base.iter().map(|p| p[0]).sum::<f32>();
    assert!(r.base != a.base && (ink(&r) - ink(&a)).abs() < 0.05 * ink(&a));
}

#[test]
fn eval_text_size_counts_only_visible_text() {
    // cap height 0.05 of the image side; a mask that is 0 everywhere hides it
    let px_of = |src: &str| {
        let c = build(src, 1).unwrap();
        render(&c, 64, 1);
        c.text_px(1000)
    };
    let t = "text(\"AB\", size=0.05)";
    let shown = px_of(&format!("base = rgb({t})")).unwrap();
    assert!((shown - 50.0).abs() < 1.0, "{shown}");
    let none = "step(2, uv.x)";
    for src in [
        format!("base = rgb({t} * {none})"),
        format!("base = rgb({none} * {t})"),
        format!("m = {t} * {none}\nbase = mix(rgb(1), rgb(0), m)"),
        format!("base = mix(rgb(0.2), rgb({t}), {none})"),
        format!("base = mix(rgb({t}), rgb(0.2), 1 - {none})"),
        format!("unused = {t}\nbase = rgb(0.5)"),
    ] {
        assert_eq!(px_of(&src), None, "{src}");
    }
    // through a variable, a partial mask, or a roughness map: still counted
    for src in [
        format!("m = {t}\nbase = rgb(m * step(0.5, uv.x))"),
        format!("base = mix(rgb(0.2), rgb(1), {t})"),
        format!("base = rgb(0.5)\nrough = 0.5 + 0.3 * {t}"),
    ] {
        assert_eq!(px_of(&src), Some(shown), "{src}");
    }
    // read only through a blur: still counted; a blur of masked text is not
    assert_eq!(
        px_of(&format!("base = rgb(blur({t}, r=0.01))")),
        Some(shown)
    );
    assert_eq!(
        px_of(&format!("base = rgb(blur({t} * {none}, r=0.01))")),
        None
    );
}

#[test]
fn eval_text_in_tiles() {
    // numbering the cells of a 3x2 grid: every cell carries ink, the joint does not
    let c = build(
        "t = tiles(uv*vec(3,2), mortar=0)\nbase = rgb(text(t.cell.x + 3*t.cell.y + 1, p=t.local, size=0.5))",
        1,
    )
    .unwrap();
    let img = render(&c, 96, 1);
    for cy in 0..2 {
        for cx in 0..3 {
            let mut ink = 0.0;
            for y in 0..48 {
                for x in 0..32 {
                    ink += img.base[(cy * 48 + y) * 96 + cx * 32 + x][0];
                }
            }
            assert!(ink > 20.0, "cell {cx},{cy} is empty");
        }
    }
}

#[test]
fn eval_limits_untrusted() {
    // long chains and deep nesting: a clean error, never a stack overflow
    let chain = format!("base = rgb({})", vec!["uv.x"; 5000].join("+"));
    assert!(fails(&chain).contains("too deeply nested"));
    let parens = format!("base = rgb({}uv.x{})", "(".repeat(5000), ")".repeat(5000));
    assert!(fails(&parens).contains("too deeply nested"));
    let negs = format!("base = rgb({}uv.x)", "-".repeat(5000));
    assert!(fails(&negs).contains("too deeply nested"));
    let big = format!("base = rgb({})", vec!["(uv.x+1)"; 40_000].join("*0+"));
    assert!(fails(&big).contains("file too large") || fails(&big).contains("nested"));
    // a long but reasonable sum still works
    let ok = format!("base = rgb({})", vec!["uv.x*0.001"; 120].join("+"));
    assert!((px(&gray(&ok, 8), 0.5, 0.5)[0] - 0.06).abs() < 0.01);
    // nesting just under the limit parses, compiles and renders from a test thread's 2 MB
    // stack, in debug and release builds alike
    let deep = format!("base = rgb({}uv.x{})", "abs(".repeat(185), ")".repeat(185));
    assert!((px(&gray(&deep, 4), 0.625, 0.5)[0] - 0.625).abs() < 1e-5);
    let deep = format!("base = rgb({}uv.x{})", "(".repeat(185), ")".repeat(185));
    assert!((px(&gray(&deep, 4), 0.625, 0.5)[0] - 0.625).abs() < 1e-5);
    assert!(crate::check(&deep).is_ok());
    // multi-argument calls, blur passes and def expansion near the limit
    let deep = format!(
        "base = rgb({}uv.x{})",
        "mix(0, ".repeat(90),
        ", 1)".repeat(90)
    );
    let _ = gray(&deep, 4);
    let deep = format!(
        "base = rgb(blur({}uv.x{}, r=2))",
        "abs(".repeat(180),
        ")".repeat(180)
    );
    let _ = gray(&deep, 8);
    let mut src = "def c0(x) = abs(abs(abs(abs(x))))\n".to_string();
    for i in 1..30 {
        src += &format!("def c{i}(x) = abs(abs(abs(abs(c{}(x)))))\n", i - 1);
    }
    src += "base = rgb(c29(uv.x))";
    let e = build(&src, 1)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.is_empty() || e.contains("nested"), "{e}");
    if e.is_empty() {
        let _ = gray(&src, 4);
    }
    // exponential def expansion: stops on the budget, quickly
    let mut src = "def d0(x) = x*1.01+0.1\n".to_string();
    for i in 1..30 {
        src += &format!("def d{i}(x) = d{}(x) + d{}(x)\n", i - 1, i - 1);
    }
    src += "base = rgb(d29(uv.x))";
    let t = std::time::Instant::now();
    assert!(fails(&src).contains("program too large"), "{}", fails(&src));
    assert!(t.elapsed().as_secs_f32() < 5.0);
    // a def chain nesting deeper than the limit
    let mut src = "def c0(x) = x\n".to_string();
    for i in 1..300 {
        src += &format!("def c{i}(x) = c{}(x)+1\n", i - 1);
    }
    src += "base = rgb(c299(uv.x))";
    assert!(fails(&src).contains("nested too deeply"));
    // too many statements: no u16 slot wrap-around
    let mut p = parse("base = rgb(0.5)").unwrap();
    let s0 = p.stmts[0].clone();
    p.stmts = (0..70_000)
        .map(|i| crate::parse::Stmt {
            name: format!("a{i}"),
            ..s0.clone()
        })
        .collect();
    p.stmts.push(s0);
    let e = compile_with(&p, 1, &[]).err().unwrap();
    assert!(e.msg.contains("too many statements"), "{e}");
    // non-finite numbers are rejected, huge blur radii stay cheap
    let huge = format!("base = rgb(1{})", "0".repeat(50));
    assert!(fails(&huge).contains("invalid number"));
    assert!(fails("param x = inf\nbase = rgb(x)").contains("invalid number"));
    assert!(fails("param x = nan\nbase = rgb(x)").contains("invalid number"));
    assert!(fails("param x = 1 [0..inf]\nbase = rgb(x)").contains("invalid number"));
    let img = gray("size 64\nbase = rgb(blur(uv.x, r=10000000))", 32);
    assert!((px(&img, 0.1, 0.5)[0] - px(&img, 0.9, 0.5)[0]).abs() < 0.2);
}

#[test]
fn eval_pow_param_and_messages() {
    // integer exponent keeps the sign of a negative base
    let img = gray("base = rgb((uv.x-0.5)^2*4)", 32);
    assert!(px(&img, 0.02, 0.5)[0] > 0.8);
    let img = gray("base = rgb(-(uv.x-0.5)^3*8)", 32);
    assert!(px(&img, 0.02, 0.5)[0] > 0.7);
    // fractional exponent: negative base clamped to 0
    let img = gray("base = rgb((uv.x-0.5)^0.5)", 32);
    assert_eq!(px(&img, 0.02, 0.5)[0], 0.0);
    // --set overrides the param line only, not later reassignments
    let p = parse("param t = 0.2\nt = t + 0.5\nbase = rgb(t)").unwrap();
    let set = [("t".to_string(), Value::Num(0.1))];
    let img = render(&compile_with(&p, 1, &set).unwrap(), 8, 1);
    assert!((px(&img, 0.5, 0.5)[0] - 0.6).abs() < 1e-5);
    // malformed hex colour after an operator: reported, not a comment
    assert!(fails("base = #12345").contains("invalid colour"));
    assert!(fails("base = rgb(0.5) + #12345").contains("invalid colour"));
    // unknown argument of text(): readable message
    let e = fails("base = rgb(text(\"A\", foo=1))");
    assert!(e.contains("text: unknown argument 'foo'"), "{e}");
}

#[test]
fn eval_exp_decays_and_stays_finite() {
    // a falloff written for the scene language works in a .ftex
    let img = gray("base = rgb(exp(-4*uv.x))", 64);
    assert!((px(&img, 0.25, 0.5)[0] - (-1f32).exp()).abs() < 0.03);
    let img = gray("base = rgb(clamp(exp(1000*uv.x), 0, 1))", 8);
    assert!(px(&img, 0.9, 0.5)[0].is_finite());
}

fn gray(src: &str, res: u32) -> crate::output::Images {
    render(&build(src, 1).unwrap(), res, 1)
}
fn fails(src: &str) -> String {
    build(src, 1).err().expect(src).to_string()
}

/// Mean jump across the tile seam (last column -> first, last row -> first) over the mean
/// jump between neighbouring pixels: about 1 when the tile repeats seamlessly.
fn seam_ratio(src: &str) -> f32 {
    let n = 64usize;
    let img = gray(src, n as u32);
    let at = |x: usize, y: usize| img.base[(y % n) * n + (x % n)][0];
    let (mut seam, mut inner) = (0.0, 0.0);
    for k in 0..n {
        seam += (at(n - 1, k) - at(n, k)).abs() + (at(k, n - 1) - at(k, n)).abs();
        for j in 0..n - 1 {
            inner += (at(j, k) - at(j + 1, k)).abs() + (at(k, j) - at(k, j + 1)).abs();
        }
    }
    let inner = inner / (n - 1) as f32;
    assert!(inner > 0.5, "flat image: {src}");
    seam / inner
}

#[test]
fn tile_seams_whatever_the_axis() {
    for e in [
        "noise(pos)",
        "fbm(pos*3)",
        "fbm(pos.yx*3)",
        "fbm(vec(-pos.y, pos.x)*2.6)",
        "fbm(vec(pos.x + pos.y, pos.y - pos.x)*2)",
        "voronoi(pos.yx*4.3).f1",
        "weave(pos.yx*8).h",
        "bricks(pos.yx*vec(3, 5)).edge",
        "wood(pos.yx*vec(2, 3), knots=0.5).ring",
        "scatter(pos.yx*5).d",
        "fill(rect(scatter(pos*5, size=0.5).local, vec(1.6, 0.5)))",
        "hex(pos.yx*vec(3, 5)).edge",
        "hex(pos*4.3).edge*hex(pos*4.3).id",
    ] {
        let r = seam_ratio(&format!("size 64 tile\nbase = rgb(clamp({e}, 0, 1))"));
        assert!(r < 2.5, "{e}: seam {r}");
    }
    let e = fails("size 64 tile\nbase = rgb(fbm(vec(pos.x + 0.37*pos.y, pos.y)))");
    assert!(e.contains("cannot repeat seamlessly"), "{e}");
}

/// The wood and weave recipes (library defs, written with primitives only) tile seamlessly.
#[test]
fn recipes_rebuild_wood_and_weave_seamlessly() {
    for (name, src) in [
        (
            "wood",
            include_str!("../../recipes/oak.ftex"),
        ),
        (
            "weave",
            include_str!("../../recipes/twill.ftex"),
        ),
    ] {
        let r = seam_ratio(src);
        assert!(r < 2.5, "{name}: seam {r}");
    }
    near(val("round(2.5)"), 3.0, 1e-6, "round half up");
    near(val("round(-0.5)"), 0.0, 1e-6, "round -0.5");
    near(val("round(-1.6)"), -2.0, 1e-6, "round negative");
}

#[test]
fn cells_ids_wrap_with_the_tile() {
    // 5 cells per image: ids repeat every 5 cells (a shift by 5 cells changes nothing), so
    // the tile is seamless
    let a = gray("size 16 tile\nbase = rgb(cells(pos*5).id)", 16);
    let b = gray(
        "size 16 tile\nbase = rgb(cells(pos*5 + vec(5, -10)).id)",
        16,
    );
    assert_eq!(a.base, b.base);
    assert!(a.base.iter().any(|v| (v[0] - a.base[0][0]).abs() > 0.05));
    near(val("cells(vec(2.25, 3.5)).local.x"), 0.25, 1e-5, "local");
    near(val("cells(vec(2.25, 3.5)).edge"), 0.25, 1e-5, "edge");
    near(val("cells(7.75).cell.x"), 7.0, 1e-5, "1D cell");
}

#[test]
fn masked_branches_fold_away() {
    // a text masked out by a constant leaves no trace: both programs draw the same thing
    let key = |label: &str| {
        let src =
            format!("param face = 0\nt = text(\"{label}\")*step(0.5, face)\nbase = rgb(0.2 + t)");
        build(&src, 1).unwrap().render_key()
    };
    assert_eq!(key("7"), key("36"));
    let on = |label: &str| {
        let src = format!("t = text(\"{label}\")*step(0.5, face)\nbase = rgb(0.2 + t)");
        build(&src, 1).unwrap().render_key()
    };
    assert_ne!(on("7"), on("36"));
}

#[test]
fn irregular_and_scatter() {
    // irregular: a float function, monotone on average, its own seed
    near(val("irregular(3.0, amount=0)"), 3.0, 1e-6, "amount 0");
    let a = val("irregular(40.0)") - val("irregular(10.0)");
    assert!(a > 20.0 && a < 40.0, "{a}");
    // scatter: a record; tiled spots stay periodic in the image
    let img = gray(
        "size 32 tile\ns = scatter(uv*6, density=0.5, size=0.4)\nbase = rgb(s.mask)",
        32,
    );
    let ink = img.base.iter().filter(|v| v[0] > 0.5).count();
    assert!(ink > 20 && ink < 600, "{ink}");
    assert!(fails("s = scatter(uv)\nbase = rgb(s.bogus)").contains("fields: mask, d, id, center"));
    // added after users could name things so: a variable or a `def` of that name still works
    near(
        val_src("irregular = 0.25\nbase = rgb(irregular)"),
        0.25,
        1e-6,
        "variable",
    );
    near(
        val_src("def cells(p) = 0.5\nbase = rgb(cells(uv))"),
        0.5,
        1e-6,
        "def",
    );
}

#[test]
fn ramp_mixes_neighbouring_stops() {
    near(val("ramp(0.25, 0, 1, 0.2)"), 0.5, 1e-5, "first half");
    near(val("ramp(0.75, 0, 1, 0.2)"), 0.6, 1e-5, "second half");
    near(val("ramp(1, 0, 1, 0.2)"), 0.2, 1e-5, "last stop");
    near(val("ramp(-3, 0.3, 1)"), 0.3, 1e-5, "clamped below");
    near(val("ramp(0.5, #000000, #ffffff).g"), 0.5, 1e-5, "colours");
    // the position is bound once: an expensive t is not computed per stop
    near(
        val("ramp(fbm(vec(0.3, 0.7))*0, 0.1, 0.9)"),
        0.1,
        1e-5,
        "expression",
    );
    assert!(fails("base = ramp(0.5, red)").contains("at least two stops"));
    // added late: a variable or a `def` of that name still works
    near(
        val_src("ramp = 0.3\nbase = rgb(ramp)"),
        0.3,
        1e-6,
        "variable",
    );
    near(
        val_src("def ramp(x) = x\nbase = rgb(ramp(0.4))"),
        0.4,
        1e-6,
        "def",
    );
}

#[test]
fn dither_keeps_the_mean_and_dist_measures_the_border() {
    // 8×8 Bayer: 64 distinct thresholds, so a 64 px image averages to the level asked
    let mut r: Vec<u32> = (0..64)
        .map(|i| (crate::noise::bayer(i % 8, i / 8) * 64.0) as u32)
        .collect();
    r.sort();
    assert_eq!(r, (0..64).collect::<Vec<_>>());
    for t in [0.1f32, 0.3, 0.5, 0.77] {
        let img = gray(&format!("size 64\nbase = rgb(dither({t}))"), 64);
        let m = img.base.iter().map(|v| v[0]).sum::<f32>() / img.base.len() as f32;
        assert!((m - t).abs() < 0.02, "{t}: {m}");
        assert!(img.base.iter().all(|v| v[0] == 0.0 || v[0] == 1.0));
    }
    near(val("dither(1, levels=4)"), 1.0, 1e-6, "top level");
    // dist: a disc of radius 0.25 at the centre, measured in uv
    let src =
        "size 128\nd = dist(fill(circle(uv - 0.5, 0.25), soft=0))\nbase = rgb(clamp(d + 0.5))";
    let img = gray(src, 128);
    let at = |u: f32, v: f32| px(&img, u, v)[0] - 0.5;
    near(at(0.5, 0.5), -0.25, 0.012, "centre");
    near(at(0.95, 0.5), 0.2, 0.012, "outside");
    near(at(0.75, 0.5), 0.0, 0.012, "border");
    // outline: a ring on the border only
    let ring = gray(
        "size 128\nbase = rgb(outline(fill(circle(uv - 0.5, 0.25)), w=0.02))",
        128,
    );
    assert!(px(&ring, 0.75, 0.5)[0] > 0.5 && px(&ring, 0.5, 0.5)[0] < 0.1);
    assert!(fails("base = rgb(outline(0.5, w=0.1, x=2))").contains("outline"));
}

#[test]
fn tile_one_axis() {
    // `tile x`: seamless along u only; the v frequency is left as written
    let seam = |src: &str| {
        let n = 64usize;
        let img = gray(src, n as u32);
        let at = |x: usize, y: usize| img.base[(y % n) * n + (x % n)][0];
        let (mut sx, mut sy, mut inner) = (0.0, 0.0, 0.0);
        for k in 0..n {
            sx += (at(n - 1, k) - at(0, k)).abs();
            sy += (at(k, n - 1) - at(k, 0)).abs();
            for j in 0..n - 1 {
                inner += (at(j, k) - at(j + 1, k)).abs();
            }
        }
        let inner = inner / (n - 1) as f32;
        (sx / inner, sy / inner)
    };
    let (x, y) = seam("size 64 tile x\nbase = rgb(fbm(pos*vec(3.3, 2.7)))");
    assert!(x < 2.5 && y > 2.5, "x {x} y {y}");
    let (x, y) = seam("size 64 tile y\nbase = rgb(fbm(pos*vec(3.3, 2.7)))");
    assert!(x > 2.5 && y < 2.5, "x {x} y {y}");
    // a gradient along v tiles along u: no frequency warning, no fit on v
    let c = build(
        "size 64 tile x\nb = bricks(pos*vec(4, 2.5))\nbase = rgb(b.mask*(1 - uv.y))",
        1,
    )
    .unwrap();
    assert_eq!(c.wrap, [true, false]);
    assert!(fails("size 64 tile z\nbase = rgb(0.5)").contains("`x`, `y`"));
}

#[test]
fn tile_warns_when_the_frequency_changes() {
    let w = |e: &str| {
        build(
            &format!("size 64 tile\nb = bricks({e})\nbase = rgb(b.mask)"),
            1,
        )
        .unwrap()
        .warnings
    };
    // a turn that cannot repeat snaps to the nearest angle that does, and says so
    let turned = w("rot(pos*4, 20)");
    assert!(
        turned
            .iter()
            .any(|m| m.contains("20° turns to 18.4°") && m.contains("line 2")),
        "{turned:?}"
    );
    for e in ["rot(pos*vec(6, 20), -35)", "rot(pos*vec(3, 24), 30)", "rot(pos*5, 63)"] {
        let r = seam_ratio(&format!(
            "size 64 tile\nbase = rgb(voronoi({e}).edge)"
        ));
        assert!(r < 2.5, "{e}: seam {r}");
    }
    // turned before a stretch: few angles keep the low frequency, the nearest that repeats wins
    let low = w("rot(pos, 25)*vec(4, 14)");
    assert!(low.iter().any(|m| m.contains("25° turns to 26.6°")), "{low:?}");
    let r = seam_ratio("size 64 tile\nbase = rgb(voronoi(rot(pos, 25)*vec(4, 14)).edge)");
    assert!(r < 2.5, "low: seam {r}");
    let r = seam_ratio("size 64 tile\nbase = rgb(strata(rot(pos, 25)*vec(4, 14), levels=3).h)");
    assert!(r < 2.5, "strata: seam {r}");
    assert!(w("pos*0.3").iter().any(|m| m.contains("whole periods")));
    assert!(w("rot(pos*4, 45)").is_empty());
    assert!(w("pos*4.2").is_empty());
}

#[test]
fn vec3_noise_is_solid() {
    // a vec3 coordinate: 3D noise, changing along z as along x and y
    for f in ["noise", "perlin", "fbm", "ridged"] {
        let at = |z: f32| val(&format!("{f}(vec(0.37, 0.61, {z})*3)"));
        let (a, b) = (at(0.0), at(0.5));
        assert!(
            (0.0..=1.0).contains(&a) && (a - b).abs() > 1e-3,
            "{f}: {a} {b}"
        );
        let img = gray(
            &format!("size 32\nbase = rgb({f}(vec(uv.x, uv.y, 0.3)*4))"),
            32,
        );
        let m = img.base.iter().map(|v| v[0]).sum::<f32>() / img.base.len() as f32;
        assert!((m - 0.5).abs() < 0.2, "{f}: mean {m}");
    }
    assert!(
        fails("size 32 tile\nbase = rgb(fbm(vec(pos.x, pos.y, 1)))").contains("does not repeat")
    );
    // the triplanar recipe of the mesh topic compiles
    build(
        "def slab(q) = bricks(q*5, w=1, h=1).mask\n\
         w = pow(abs(n), vec(4, 4, 4)); w = w/(w.x + w.y + w.z)\n\
         t = slab(wpos.yz)*w.x + slab(wpos.xz)*w.y + slab(wpos.xy)*w.z\n\
         base = rgb(t*fbm(wpos*6))",
        1,
    )
    .unwrap();
}

#[test]
fn parquet_patterns_tile() {
    for e in [
        "herringbone(pos*8, n=3).edge",
        "chevron(pos*6).edge*chevron(pos*6).id",
        "strands(pos*8, len=2, width=0.3).h",
        "strands(pos.yx*vec(6, 9), angle=30, n=3).h",
        "panels(pos*3, depth=5).edge*4",
        "panels(pos.yx*vec(2, 3), gap=0.1).mask",
        "scatter(pos*4, size=1.2, n=3, cluster=0.7, aspect=0.4).mask",
    ] {
        let r = seam_ratio(&format!("size 64 tile\nbase = rgb(clamp({e}, 0, 1))"));
        assert!(r < 2.5, "{e}: seam {r}");
    }
}

#[test]
fn scatter_local_turns_with_the_spot() {
    // spin 0: `.local` is the offset from the centre in radii, upright
    let src = |spin: f32| {
        format!(
            "size 64\ns = scatter(uv*4, density=1, size=0.4, spin={spin})\n\
             base = rgb(fill(rect(s.local, vec(1.6, 0.4))))"
        )
    };
    let flat = gray(&src(0.0), 64);
    let b = ink_box(&flat);
    assert!(b[2] - b[0] > 0.5 && b[3] - b[1] > 0.5, "{b:?}");
    let ink = |img: &crate::output::Images| img.base.iter().filter(|v| v[0] > 0.5).count();
    assert!(ink(&flat) > 30);
    let turned = gray(&src(1.0), 64);
    assert!(flat.base != turned.base);
    assert!(ink(&turned) > 30);
}

#[test]
fn pattern_params_are_checked_and_bounded() {
    assert!(fails("w = wood(uv, rings=pow(10, 40))\nbase = rgb(w.ring)").contains("not finite"));
    assert!(fails("w = weave(uv*8, pat=2, a=4, b=2)\nbase = rgb(w.h)").contains("coprime"));
    assert!(fails("w = wood(uv, bogus=1)\nbase = rgb(w.ring)").contains("valid: rings"));
    // huge values are clamped: no overflow in the weave repeat, rings stay visible
    build(
        "w = weave(uv*8, pat=1, a=2000000000, b=2000000000)\nbase = rgb(w.h)",
        1,
    )
    .unwrap();
    let img = gray("w = wood(uv, rings=99999999)\nbase = rgb(w.ring)", 16);
    assert!(img.base.iter().any(|v| v[0] > 0.2), "rings vanished");
}
/// Bounding box of the ink (> 0.5) in uv: [x0, y0, x1, y1].
fn ink_box(img: &crate::output::Images) -> [f32; 4] {
    let r = img.res as usize;
    let mut b = [1.0f32, 1.0, 0.0, 0.0];
    for (i, p) in img.base.iter().enumerate() {
        if p[0] > 0.5 {
            let (u, v) = ((i % r) as f32 / r as f32, (i / r) as f32 / r as f32);
            b = [b[0].min(u), b[1].min(v), b[2].max(u), b[3].max(v)];
        }
    }
    b
}

#[test]
fn eval_def() {
    // defaults, named arguments, globals read at call time, default depending on a parameter
    let img = gray(
        "g = 0.1\ndef f(a, b=2, c=a*b) = a*g + b/100 + c/1000\nbase = rgb(f(3) + f(1, c=0, b=5))",
        8,
    );
    assert!((px(&img, 0.5, 0.5)[0] - (0.3 + 0.02 + 0.006 + 0.1 + 0.05)).abs() < 1e-6);
    // the argument is evaluated once: sq(fbm) is the square of the same noise
    let a = gray("def sq(x) = x*x\nbase = rgb(sq(fbm(uv*4)))", 32);
    let b = gray("n = fbm(uv*4)\nbase = rgb(n*n)", 32);
    assert_eq!(a.base, b.base);
    // string parameter, def calling a def, grid-typed argument, blur inside a def
    let a = gray(
        "def t(s, h) = text(s, size=h)\ndef u(s) = t(s, 0.3)\nbase = rgb(u(\"A7\"))",
        48,
    );
    let b = gray("base = rgb(text(\"A7\", size=0.3))", 48);
    assert_eq!(a.base, b.base);
    let img = gray(
        "def id(g) = g.id\ng = grid(uv, 2, 2)\nbase = rgb(id(g)/3)",
        8,
    );
    assert!((px(&img, 0.9, 0.9)[0] - 1.0).abs() < 1e-6);
    let img = gray(
        "def b(x) = blur(x*1, r=0.05)\nbase = rgb(b(step(0.5, uv.x)))",
        64,
    );
    assert!(px(&img, 0.1, 0.5)[0] < 0.01 && px(&img, 0.9, 0.5)[0] > 0.99);
    assert!((px(&img, 0.5, 0.5)[0] - 0.5).abs() < 0.1);
    // errors: recursion, missing / unknown / extra argument, reserved name, faulty body
    assert!(fails("def f(x) = f(x)\nbase = rgb(f(1))").contains("recursion"));
    assert!(fails("def f(x) = g(x)\ndef g(x) = f(x)\nbase = rgb(f(1))").contains("recursion"));
    assert!(fails("def f(x, y) = x\nbase = rgb(f(1))").contains("missing argument 'y'"));
    assert!(fails("def f(x) = x\nbase = rgb(f(1, z=2))").contains("unknown argument 'z'"));
    assert!(fails("def f(x) = x\nbase = rgb(f(1, 2))").contains("too many"));
    assert!(fails("def mix(x) = x\nbase = rgb(1)").contains("reserved"));
    let e = fails("def f(x) = x + nope\n\nbase = rgb(f(1))");
    assert!(
        e.starts_with("line 1:") && e.contains("in f(), called at line 3"),
        "{e}"
    );
    // a def is only visible after its line
    assert!(fails("base = rgb(f(1))\ndef f(x) = x").contains("unknown function"));
}

#[test]
fn eval_reductions() {
    let v = |src: &str| px(&gray(src, 8), 0.5, 0.5)[0];
    assert!((v("base = rgb(sum(i, 0..5, i)/100)") - 0.1).abs() < 1e-6);
    assert!((v("base = rgb(prod(i, 1..4, i)/10)") - 0.6).abs() < 1e-6);
    assert!((v("base = rgb(max(i, 2..5, i/10))") - 0.4).abs() < 1e-6);
    assert!((v("base = rgb(min(i, 2..5, i/10))") - 0.2).abs() < 1e-6);
    // computed constant bounds, nested reductions, index restored afterwards
    assert!(
        (v("param n = 3\ni = 0.5\nbase = rgb(sum(i, 0..n, sum(j, 0..2, i*j))/100 + i)") - 0.53)
            .abs()
            < 1e-6
    );
    // min/max with more than two arguments
    assert!((v("base = rgb(max(0.1, 0.7, 0.3) - min(0.5, 0.2, 0.4))") - 0.5).abs() < 1e-6);
    // unrolled = written by hand; sel of strings with a constant index after unrolling
    let a = gray(
        "base = rgb(max(k, 0..3, text(sel(k, \"A\", \"\", \"C\"), at=vec(0.2 + 0.3*k, 0.5), size=0.2)))",
        64,
    );
    let b = gray(
        "base = rgb(max(text(\"A\", at=vec(0.2, 0.5), size=0.2), text(\"C\", at=vec(0.8, 0.5), size=0.2)))",
        64,
    );
    assert_eq!(a.base, b.base);
    assert!(fails("base = rgb(sum(i, 0..300, i))").contains("too many iterations"));
    assert!(fails("base = rgb(sum(i, 0..200, sum(j, 0..200, 1)))").contains("too many"));
    assert!(fails("base = rgb(sum(i, 0..uv.x, i))").contains("constants"));
    assert!(fails("base = rgb(sum(i, 3..3, i))").contains("empty range"));
    assert!(fails("base = rgb(0..3)").contains("a..b"));
    assert!(fails("base = rgb(sum(1, 2))").contains("a range"));
}

#[test]
fn eval_grid() {
    // 4x2 cells in the rectangle (0.2,0.2)-(0.8,0.6)
    let src = "g = grid(uv, 4, 2, at=vec(0.2, 0.2), size=vec(0.6, 0.4))\n";
    let f = |e: &str, u: f32, v: f32| px(&gray(&format!("{src}base = {e}"), 100), u, v);
    let p = f("vec(g.i, g.j, g.id)/10", 0.55, 0.45);
    assert!((p[0] - 0.2).abs() < 1e-6 && (p[1] - 0.1).abs() < 1e-6 && (p[2] - 0.6).abs() < 1e-6);
    // outside: indices -1, inside 0, line = distance to the rectangle
    let p = f("vec(g.i + 2, g.inside, g.line)", 0.105, 0.455);
    assert!((p[0] - 1.0).abs() < 1e-6 && p[1] == 0.0 && (p[2] - 0.095).abs() < 1e-3);
    let p = f("vec(g.inside, g.line, g.local.x)", 0.205, 0.305);
    assert!(p[0] == 1.0 && (p[1] - 0.005).abs() < 1e-3 && (p[2] - 0.005 / 0.15).abs() < 1e-2);
    let p = f("vec(g.cell, 0) + vec(g.center, 0)", 0.705, 0.505);
    assert!((p[0] - (0.15 + 0.725)).abs() < 1e-5 && (p[1] - (0.2 + 0.5)).abs() < 1e-5);
    // number per cell centred with at=g.center: ink in every cell, none outside
    let img = gray(
        &format!("{src}base = rgb(text(g.id + 1, at=g.center, fit=g.cell*0.7))"),
        200,
    );
    for j in 0..2 {
        for i in 0..4 {
            let mut ink = 0.0;
            for y in 0..40 {
                for x in 0..30 {
                    ink += img.base[(40 + j * 40 + y) * 200 + 40 + i * 30 + x][0];
                }
            }
            assert!(ink > 20.0, "cell {i},{j} is empty");
        }
    }
    assert_eq!(px(&img, 0.1, 0.5)[0] + px(&img, 0.5, 0.8)[0], 0.0);
    assert!(fails("g = grid(uv, 2, 2)\nbase = rgb(g.foo)").contains("fields: i, j, id"));
    assert!(fails("g = grid(uv, 2, 2, at=uv)\nbase = rgb(1)").contains("constant vec2"));
}

#[test]
fn eval_text_fit() {
    // the ink bounding box fits in fit, centred on at, and fills it along one axis
    let fit_box = |s: &str, rot: f32| {
        ink_box(&gray(
            &format!("base = rgb(text({s}, at=vec(0.5, 0.4), fit=vec(0.6, 0.3), rot={rot}))"),
            256,
        ))
    };
    for (s, rot) in [
        ("\"36\"", 0.0),
        ("\"19-36 EVEN\"", 0.0),
        ("\"36\"", 90.0),
        ("\"1st 12\"", 30.0),
    ] {
        let b = fit_box(s, rot);
        let e = 0.006;
        assert!(
            b[0] >= 0.2 - e && b[2] <= 0.8 + e && b[1] >= 0.25 - e && b[3] <= 0.55 + e,
            "{s} {b:?}"
        );
        // (slanted text: the corners of the rotated rectangle carry no ink)
        let t = if rot == 30.0 { 0.05 } else { 0.02 };
        assert!(b[2] - b[0] > 0.6 - t || b[3] - b[1] > 0.3 - t, "{s} {b:?}");
        assert!(
            (b[0] + b[2] - 1.0).abs() < t && (b[1] + b[3] - 0.8).abs() < t,
            "{s} {b:?}"
        );
    }
    // never enlarged beyond size; float fit = square box; fit follows `aspect`
    let a = gray("base = rgb(text(\"7\", size=0.1, fit=vec(0.9, 0.9)))", 64);
    let b = gray("base = rgb(text(\"7\", size=0.1))", 64);
    assert_eq!(a.base, b.base);
    let a = gray("base = rgb(text(\"1234567\", fit=0.5))", 64);
    let b = gray("base = rgb(text(\"1234567\", fit=vec(0.5, 0.5)))", 64);
    assert_eq!(a.base, b.base);
    let b = ink_box(&gray(
        "base = rgb(text(\"1234567\", fit=vec(0.5, 0.5), aspect=2))",
        256,
    ));
    assert!(
        (b[2] - b[0] - 0.5).abs() < 0.02 && (b[3] - b[1] - 0.5 * 12.0 / 61.0 * 2.0).abs() < 0.05,
        "{b:?}"
    );
    // per-pixel fit and per-pixel number: same render as constants
    let a = gray(
        "base = rgb(text(17 + floor(uv.x), fit=vec(0.5 + floor(uv.y), 0.5)))",
        64,
    );
    let b = gray("base = rgb(text(\"17\", fit=vec(0.5, 0.5)))", 64);
    assert_eq!(a.base, b.base);
}

#[test]
fn eval_input_color() {
    let p = parse("base = color*0.5").unwrap();
    let c = compile_with(&p, 1, &[]).unwrap();
    assert!(c.uses_color);
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [0.5, 0.5, 0.5]); // default white
    let set = [("color".to_string(), Value::Str("#ff0000".into()))];
    let c = compile_with(&p, 1, &set).unwrap();
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [0.5, 0.0, 0.0]);
    // `param color` receives it; a variable shadows it; unread it is accepted
    let p = parse("param color = #00ff00\nbase = color").unwrap();
    let c = compile_with(&p, 1, &[]).unwrap();
    assert!(c.uses_color);
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [0.0, 1.0, 0.0]);
    let c = compile_with(&p, 1, &set).unwrap();
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [1.0, 0.0, 0.0]);
    let p = parse("color = rgb(0.2)\nbase = color").unwrap();
    assert!(!compile_with(&p, 1, &set).unwrap().uses_color);
    let p = parse("base = rgb(0.5)").unwrap();
    assert!(!compile_with(&p, 1, &set).unwrap().uses_color);
    let bad = [("color".to_string(), Value::Str("nope".into()))];
    assert!(compile_with(&parse("base = color").unwrap(), 1, &bad).is_err());
}

#[test]
fn eval_inputs_face_aspect() {
    let p = parse("base = rgb(face/4, aspect/4, 0)").unwrap();
    let n = |v: f32| Value::Num(v);
    let c = compile_with(&p, 1, &[]).unwrap();
    assert!(c.uses_face && c.uses_aspect);
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [0.25, 0.25, 0.0]); // face 1, aspect 1
    let set = vec![
        ("face".to_string(), Value::Str("2".into())),
        ("aspect".to_string(), n(3.0)),
    ];
    let c = compile_with(&p, 1, &set).unwrap();
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [0.5, 0.75, 0.0]);
    // constant: valid as a named argument; a variable or param of the same name shadows it
    assert!(build("base = rgb(text(\"A\", aspect=aspect))", 1).is_ok());
    let p = parse("param aspect = 2\nface = 0.5\nbase = rgb(face, aspect/4, 0)").unwrap();
    let c = compile_with(&p, 1, &[("aspect".to_string(), n(3.0))]).unwrap();
    assert!(!c.uses_face && !c.uses_aspect);
    assert_eq!(px(&render(&c, 8, 1), 0.5, 0.5), [0.5, 0.75, 0.0]);
    // unused inputs are accepted (and unread); bad values are not
    let p = parse("base = rgb(0.5)").unwrap();
    let c = compile_with(&p, 1, &[("face".to_string(), n(0.0))]).unwrap();
    assert!(!c.uses_face && !c.uses_aspect);
    assert!(compile_with(&p, 1, &[("aspect".to_string(), Value::Str("x".into()))]).is_err());
}

#[test]
fn eval_text_fit_ref() {
    // fit alone: "7" is drawn taller than "36"; with fit_ref both use the scale of "00"
    let h = |s: &str, r: &str| {
        let b = ink_box(&gray(
            &format!("base = rgb(text({s}, fit=vec(0.5, 0.8){r}))"),
            128,
        ));
        b[3] - b[1]
    };
    assert!(h("\"7\"", "") > 1.5 * h("\"36\"", ""));
    let r = ", fit_ref=\"00\"";
    let (a, b, c) = (h("\"7\"", r), h("\"36\"", r), h("\"00\"", ""));
    assert!((a - b).abs() < 0.02 && (a - c).abs() < 0.02, "{a} {b} {c}");
    // a string wider than the reference still fits its box; a number is a valid reference
    assert!((h("\"1234\"", r) - h("\"1234\"", "")).abs() < 1e-6);
    assert!((h("7", ", fit_ref=88") - h("\"88\"", "")).abs() < 0.02);
    assert!(fails("base = rgb(text(\"7\", fit=0.5, fit_ref=uv.x))").contains("fit_ref"));
}

#[test]
fn eval_text_per_pixel() {
    // per-pixel rot = constant rot
    let a = gray(
        "base = rgb(text(\"AB\", size=0.3, rot=40 + floor(uv.x)))",
        64,
    );
    let b = gray("base = rgb(text(\"AB\", size=0.3, rot=40))", 64);
    assert_eq!(a.base, b.base);
    assert!(a.base != gray("base = rgb(text(\"AB\", size=0.3))", 64).base);
    // rot depending on the cell: left half upright, right half rotated by 90 degrees
    let a = gray(
        "g = grid(uv, 2, 1)\nbase = rgb(text(\"AB\", at=g.center, size=0.2, rot=90*g.i))",
        64,
    );
    let l = gray("base = rgb(text(\"AB\", at=vec(0.25, 0.5), size=0.2))", 64);
    let r = gray(
        "base = rgb(text(\"AB\", at=vec(0.75, 0.5), size=0.2, rot=90))",
        64,
    );
    for (i, p) in a.base.iter().enumerate() {
        assert_eq!(*p, if i % 64 < 32 { l.base[i] } else { r.base[i] });
    }
    // string chosen per pixel (sel of strings, constant numbers allowed), via variable or def
    let pick = "g = grid(uv, 3, 1)\ns = sel(g.i, \"EVEN\", 12, \"\")\ndef t(s) = text(s, at=g.center, fit=g.cell*0.8)\nbase = rgb(t(s))";
    let a = gray(pick, 96);
    let b = gray(
        "base = rgb(text(\"EVEN\", at=vec(1/6, 0.5), fit=vec(0.8/3, 0.8)) + text(\"12\", at=vec(0.5, 0.5), fit=vec(0.8/3, 0.8)))",
        96,
    );
    for (p, q) in a.base.iter().zip(&b.base) {
        assert!((p[0] - q[0]).abs() < 1e-3);
    }
    assert!(a.base.iter().any(|p| p[0] > 0.99));
    assert!(fails("base = rgb(sel(uv.x, \"a\", \"b\"))").contains("string"));
    assert!(fails("base = rgb(text(sel(uv.x, \"a\", uv.y)))").contains("constants"));
    // atan2: quarter turn
    let img = gray("base = rgb(atan2(uv.y - 0.5, uv.x - 0.5)/3.14159265)", 64);
    assert!((px(&img, 0.5, 0.9)[0] - 0.5).abs() < 0.02);
}

#[test]
fn passes_compute_only_what_they_read() {
    // `c` feeds the output only: the blur pass skips it; `h = h*2` needs the first `h`
    let src = "a = noise(uv*5)\nc = fbm(uv*9)\nh = a\nh = h*2\nb = blur(h, r=0.02)\ng = grad(h)\nbase = rgb(b + c + g.x)";
    let c = build(src, 1).unwrap();
    assert_eq!(c.pass_need[0], [true, false, true, true]);
    // the grad pass comes after `b`, which it does not read either
    assert_eq!(c.pass_need[1], [true, false, true, true, false]);
    // the same picture as computing every statement before each pass
    let mut all = build(src, 1).unwrap();
    for n in all.pass_need.iter_mut() {
        n.iter_mut().for_each(|x| *x = true);
    }
    let (a, b) = (render(&c, 64, 1), render(&all, 64, 1));
    assert!(a.base == b.base);
}

#[test]
fn sel_computes_only_the_picked_choice() {
    // choices are statements of their own: computed on demand, only where picked
    let a = "rgb(noise(uv*9), 0.2, text(\"7\", at=vec(0.25,0.5), size=0.3))";
    let b = "rgb(0.1, voronoi(uv*7).f1, text(\"BAR\", at=vec(0.75,0.5), size=0.2))";
    let src =
        format!("a = {a}\nb = {b}\nunused = noise(uv*3)\nk = floor(uv.x*2)\nbase = sel(k, a, b)");
    let c = build(&src, 1).unwrap();
    let slot = |n: usize| c.stmts[n].0 as usize;
    assert!(
        c.lazy[slot(0)] && c.lazy[slot(1)] && c.lazy[slot(2)],
        "a, b, unused on demand"
    );
    assert!(
        !c.lazy[slot(3)] && !c.lazy[c.base.0 as usize],
        "index and output in order"
    );
    // same statements (same noise seeds), both choices computed everywhere
    let both = src.replace("sel(k, a, b)", "a*(1-k) + b*k");
    assert!(!build(&both, 1).unwrap().lazy[slot(0)]);
    let (sel, both) = (render(&c, 64, 2), render(&build(&both, 1).unwrap(), 64, 2));
    assert!(sel.base == both.base && sel.height == both.height);
    // a chain of on-demand statements longer than the depth bound still renders the same
    let mut chain = String::from("v0 = noise(uv*5)\n");
    for i in 1..200 {
        chain += &format!("v{i} = v{} * 0.99 + 0.01\n", i - 1);
    }
    let lazy = gray(
        &format!("{chain}base = rgb(sel(floor(uv.x*2), v199, 0.5))"),
        32,
    );
    let plain = gray(&format!("{chain}base = rgb(v199)"), 32);
    for (i, p) in lazy.base.iter().enumerate() {
        if i % 32 < 16 {
            assert_eq!(*p, plain.base[i], "pixel {i}");
        }
    }
}

#[test]
fn def_returns_text() {
    let same = |a: &str, b: &str| {
        let (x, y) = (gray(a, 48), gray(b, 48));
        assert!(x.base == y.base, "{a}\n  differs from\n{b}");
        assert!(x.base.iter().any(|p| p[0] > 0.5), "{a}: no ink");
    };
    let syms = "def sym(i) = sel(i, \"BAR\", \"7\", \"BELL\")\n";
    // constant index, per-pixel index, through a variable, a string argument passed through
    same(
        &format!("{syms}base = rgb(text(sym(1), size=0.5))"),
        "base = rgb(text(\"7\", size=0.5))",
    );
    same(
        &format!("{syms}k = floor(uv.x*3)\nbase = rgb(text(sym(k), at=vec(0.5,0.5), size=0.2))"),
        "k = floor(uv.x*3)\nbase = rgb(text(sel(k, \"BAR\", \"7\", \"BELL\"), at=vec(0.5,0.5), size=0.2))",
    );
    same(
        &format!("{syms}s = sym(2)\nbase = rgb(text(s, size=0.3))"),
        "base = rgb(text(\"BELL\", size=0.3))",
    );
    same(
        "def lbl(s, n=\"9\") = sel(n, s, \"X\")\nbase = rgb(text(lbl(\"AB\", 0), size=0.3))",
        "base = rgb(text(\"AB\", size=0.3))",
    );
    same(
        &format!("{syms}base = rgb(max(k, 0..3, text(sym(k), at=vec(0.2+0.3*k, 0.5), size=0.1)))"),
        "base = rgb(max(k, 0..3, text(sel(k, \"BAR\", \"7\", \"BELL\"), at=vec(0.2+0.3*k, 0.5), size=0.1)))",
    );
    // a string used as a number: clear error
    let e = fails(&format!("{syms}base = rgb(sym(1))"));
    assert!(e.contains("line 2"), "{e}");
}

/// Value of a float expression (constants folded, else rendered at the image centre).
fn val_src(src: &str) -> f32 {
    gray(src, 1).base[0][0]
}
fn val(expr: &str) -> f32 {
    gray(&format!("base = {expr}"), 1).base[0][0]
}

fn near(a: f32, b: f32, eps: f32, what: &str) {
    assert!((a - b).abs() <= eps, "{what}: {a} vs {b}");
}

#[test]
fn eval_sign() {
    near(val("sign(-0.3)"), -1.0, 0.0, "negative");
    near(val("sign(2)"), 1.0, 0.0, "positive");
    near(val("sign(0)"), 0.0, 0.0, "zero");
    near(val("sign(vec(-2, 3)).y"), 1.0, 0.0, "per component");
    // a def named sign still wins
    near(val("sign(-1)"), -1.0, 0.0, "builtin");
    let c = build("def sign(x) = 0.5\nbase = rgb(sign(-1))", 1).unwrap();
    near(render(&c, 8, 1).base[0][0], 0.5, 1e-6, "def sign");
}

#[test]
fn hash_is_a_function_of_its_value() {
    near(val("hash(5) - hash(5)"), 0.0, 0.0, "same value");
    let c = build("def h(x) = hash(x)\nbase = rgb(h(3) - hash(3) + 0.5)", 1).unwrap();
    near(render(&c, 8, 1).base[0][0], 0.5, 1e-6, "through a def");
    assert!(
        val("abs(hash(5, seed=1) - hash(5))") > 1e-4,
        "seed= decorrelates"
    );
    assert!(val("abs(hash(5) - hash(6))") > 1e-4, "values differ");
}

#[test]
fn eval_grad() {
    // units of the value per uv unit, exact on a linear ramp (borders included)
    let c = build(
        "g = grad(uv.x*2 + uv.y*0.5)\nbase = rgb(g.x*0.25, g.y, 0)",
        1,
    )
    .unwrap();
    let img = render(&c, 64, 1);
    for (u, v) in [(0.5, 0.5), (0.01, 0.3), (0.99, 0.99)] {
        near(px(&img, u, v)[0], 0.5, 1e-3, "d/du");
        near(px(&img, u, v)[1], 0.5, 1e-3, "d/dv");
    }
    // a distance has a unit gradient pointing outward: lit from the left, the right
    // side of a disc is darker
    let lit = "d = circle(uv - 0.5, 0.3)\ng = grad(d)\nbase = rgb(length(g), 0.5 + 0.5*dot(g, vec(-1, 0)), 0)";
    let img = render(&build(lit, 1).unwrap(), 128, 1);
    near(px(&img, 0.5, 0.5 + 0.2)[0], 1.0, 0.02, "unit length");
    near(px(&img, 0.3, 0.5)[1], 1.0, 0.02, "left faces the light");
    near(px(&img, 0.7, 0.5)[1], 0.0, 0.02, "right faces away");
    // tile: wraps around the seam
    let t = build(
        "size 64 tile\ng = grad(sin(uv.x*6.2832))\nbase = rgb(0.5 + g.x/16)",
        1,
    )
    .unwrap();
    let img = render(&t, 64, 1);
    near(
        px(&img, 0.0, 0.5)[0],
        0.5 + std::f32::consts::TAU / 16.0,
        0.02,
        "seam",
    );
    // a float only
    assert!(build("base = rgb(grad(uv).x)", 1).is_err());
}

#[test]
fn natural_wood_and_weave() {
    // fields, constant arguments, errors with the valid names
    let src = "size 32 tile\nscale 2\nw = wood(pos, rings=8, pores=40, rays=20)\nv = weave(pos*12, pat=1)\nbase = rgb(w.ring, w.pore + w.ray, v.h*v.warp + v.fiber*v.gap)\nheight = w.t*0 + w.board + w.edge + v.id";
    let img = render(&build(src, 1).unwrap(), 32, 1);
    let m = img.base.iter().map(|c| c[0]).sum::<f32>() / img.base.len() as f32;
    assert!((0.2..0.8).contains(&m), "ring phase mean {m}");
    let e = build("w = wood(pos)\nbase = rgb(w.grain)", 1)
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("ring") && e.contains("pore"), "{e}");
    assert!(build("base = rgb(wood(pos.x).ring)", 1).is_err());
    assert!(build("base = rgb(wood(pos, rings=uv.x).ring)", 1).is_err());
    // with tile the yarn count must hold whole repeats of the pattern
    let e = build("size 32 tile\nbase = rgb(weave(pos*7, pat=1).h)", 1)
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("repeat 3"), "{e}");
    assert!(build("size 32 tile\nbase = rgb(weave(pos*6, pat=1).h)", 1).is_ok());
    // a def of the same name still wins, and the names stay free for variables
    let c = build("def wood(p) = 0.25\nbase = rgb(wood(uv))", 1).unwrap();
    near(render(&c, 8, 1).base[0][0], 0.25, 1e-6, "def wood");
    assert!(build("weave = 0.5\nbase = rgb(weave)", 1).is_ok());
}

#[test]
fn shape_ellipse() {
    // full size like rect: exact on the axes, 0 on the edge, the circle when round
    near(
        val("ellipse(vec(0, 0), vec(0.8, 0.4))"),
        -0.2,
        1e-6,
        "centre",
    );
    near(
        val("ellipse(vec(0.4, 0), vec(0.8, 0.4))"),
        0.0,
        1e-6,
        "edge x",
    );
    near(
        val("ellipse(vec(0, -0.2), vec(0.8, 0.4))"),
        0.0,
        1e-6,
        "edge y",
    );
    near(
        val("ellipse(vec(0.6, 0), vec(0.8, 0.4))"),
        0.2,
        0.02,
        "out x",
    );
    near(
        val("ellipse(vec(0, 0.3), vec(0.8, 0.4))"),
        0.1,
        0.01,
        "out y",
    );
    let e = 0.4 * std::f32::consts::FRAC_1_SQRT_2;
    near(
        val(&format!("ellipse(vec({e}, {}), vec(0.8, 0.4))", e * 0.5)),
        0.0,
        1e-5,
        "edge",
    );
    near(val("ellipse(vec(0.3, 0.4), 0.6)"), 0.2, 1e-5, "round");
    // its fill antialiases over about a pixel like the other shapes
    let img = render(
        &build("base = fill(ellipse(uv - 0.5, vec(0.6, 0.3)))", 1).unwrap(),
        256,
        1,
    );
    let soft = img
        .base
        .iter()
        .filter(|p| p[0] > 0.02 && p[0] < 0.98)
        .count();
    assert!(soft > 200 && soft < 2500, "edge pixels {soft}");
}

#[test]
fn shape_textd() {
    // fill(textd) draws the same ink as text (within the 1-pixel ramp of each)
    let args = "\"BAR\", at=vec(0.5,0.5), size=0.3, weight=0.2";
    let t = render(&build(&format!("base = text({args})"), 1).unwrap(), 128, 1);
    let d = render(
        &build(&format!("base = fill(textd({args}))"), 1).unwrap(),
        128,
        1,
    );
    let diff = t
        .base
        .iter()
        .zip(&d.base)
        .filter(|(a, b)| (a[0] - b[0]).abs() > 0.5)
        .count();
    assert!(diff < 40, "{diff} pixels differ");
    assert!(t.base.iter().filter(|p| p[0] > 0.5).count() > 500);
    // signed: negative on a stroke, grows outward, capped at one cap height (= size)
    let v = |code: &str| {
        let img = render(&build(&format!("base = {code}"), 1).unwrap(), 64, 1);
        img.base[32 * 64 + 32][0]
    };
    // "I" is one vertical stroke through the centre, half-width 0.5*0.2*0.3 = 0.03 (pixel
    // centre 0.008 off its axis)
    near(
        v("textd(\"I\", size=0.3, weight=0.2)"),
        -0.03,
        0.01,
        "on the stroke",
    );
    let far = v("textd(\"I\", at=vec(0.9,0.5), size=0.3, weight=0.2)");
    assert!(far > 0.2 && far <= 0.3 + 1e-4, "far {far}");
    // stroke/glow work on it: an outline ring around the text, and glow outside
    let o = render(
        &build(&format!("base = stroke(textd({args}) - 0.02, 0.02)"), 1).unwrap(),
        128,
        1,
    );
    let both = o
        .base
        .iter()
        .zip(&t.base)
        .filter(|(a, b)| a[0] > 0.9 && b[0] > 0.9)
        .count();
    assert!(o.base.iter().filter(|p| p[0] > 0.9).count() > 300 && both < 20);
    // a def or variable named textd still wins
    let c = build("def textd(a) = 0.25\nbase = rgb(textd(1))", 1).unwrap();
    near(render(&c, 8, 1).base[0][0], 0.25, 1e-6, "def textd");
}

#[test]
fn shape_distances() {
    // circle: inside negative, outside positive, 0 on the edge
    near(val("circle(vec(0, 0), 0.5)"), -0.5, 1e-6, "circle centre");
    near(val("circle(vec(0.3, 0.4), 0.5)"), 0.0, 1e-6, "circle edge");
    near(val("circle(vec(1, 0), 0.5)"), 0.5, 1e-6, "circle out");
    // rect: full size, rounded corners
    near(
        val("rect(vec(0, 0), vec(0.6, 0.2))"),
        -0.1,
        1e-6,
        "rect centre",
    );
    near(
        val("rect(vec(0.5, 0), vec(0.6, 0.2))"),
        0.2,
        1e-6,
        "rect side",
    );
    near(
        val("rect(vec(0.3, 0.1), vec(0.6, 0.2))"),
        0.0,
        1e-6,
        "rect corner",
    );
    near(
        val("rect(vec(0.6, 0.5), vec(0.6, 0.2))"),
        0.5,
        1e-6,
        "rect corner out",
    );
    near(val("rect(vec(0, 0.2), 0.4)"), 0.0, 1e-6, "square");
    // corner radius 0.1: the corner is a quarter circle centred at (0.2, 0)
    let r = val("rect(vec(0.3, 0.1), vec(0.6, 0.2), 0.1)");
    near(r, 2f32.sqrt() * 0.1 - 0.1, 1e-6, "rounded corner");
    near(
        val("rect(vec(0.3, 0), vec(0.6, 0.2), 0.1)"),
        0.0,
        1e-6,
        "rounded side",
    );
    // seg: unsigned, to the segment
    near(
        val("seg(vec(0.5, 0.3), vec(0, 0), vec(1, 0))"),
        0.3,
        1e-6,
        "seg middle",
    );
    near(
        val("seg(vec(1.3, 0.4), vec(0, 0), vec(1, 0))"),
        0.5,
        1e-6,
        "seg end",
    );
    near(
        val("seg(vec(0.2, 0.2), vec(0, 0), vec(0, 0))"),
        0.2f32.hypot(0.2),
        1e-6,
        "seg point",
    );
    // star: inside at the centre, a point reaches r, the notch r*inner
    // centre: the notches (radius 0.2) are the nearest edge points
    near(val("star(vec(0, 0), 0.4)"), -0.2, 1e-5, "star centre");
    near(val("star(vec(0, -0.4), 0.4)"), 0.0, 1e-6, "star point");
    assert!(val("star(vec(0, -0.45), 0.4)") > 0.04, "beyond the point");
    let notch = val("star(vec(0.2*sin(36*3.14159265/180), -0.2*cos(36*3.14159265/180)), 0.4)");
    near(notch, 0.0, 1e-5, "star notch");
    assert!(
        val("star(vec(0, 0.3), 0.4)") > 0.0,
        "below: between two points"
    );
    // poly: concave L shape (the notch is outside), either winding
    let l = "vec(0,0), vec(1,0), vec(1,0.4), vec(0.4,0.4), vec(0.4,1), vec(0,1)";
    near(
        val(&format!("poly(vec(0.2, 0.2), {l})")),
        -0.2,
        1e-6,
        "poly inside",
    );
    near(
        val(&format!("poly(vec(0.7, 0.7), {l})")),
        0.3,
        1e-6,
        "poly notch",
    );
    near(
        val(&format!("poly(vec(0.7, 0.6), {l})")),
        0.2,
        1e-6,
        "poly notch side",
    );
    near(
        val(&format!("poly(vec(0.2, 0.7), {l})")),
        -0.2,
        1e-6,
        "poly arm",
    );
    near(
        val(&format!("poly(vec(1.5, 0.2), {l})")),
        0.5,
        1e-6,
        "poly out",
    );
    let rev = "vec(0,1), vec(0.4,1), vec(0.4,0.4), vec(1,0.4), vec(1,0), vec(0,0)";
    near(
        val(&format!("poly(vec(0.2, 0.7), {rev})")),
        -0.2,
        1e-6,
        "poly reversed",
    );
    // smin: below min where both are close, min elsewhere
    near(val("smin(0.3, 1)"), 0.3, 1e-6, "smin far");
    near(val("smin(0.2, 0.2, 0.1)"), 0.2 - 0.025, 1e-6, "smin equal");
    near(val("-smin(-0.2, -0.5)"), 0.5, 1e-6, "smooth intersection");
    // the per-pixel path agrees with the folded one
    let img = gray("p = uv - 0.5\nbase = 0.5 + circle(p, 0.2)", 64);
    near(
        crate::eval::tests::px(&img, 0.5, 0.5)[0],
        0.5 - 0.2 + 0.011,
        0.012,
        "rendered",
    );
}

#[test]
fn shape_bez_accuracy() {
    // against a dense sampling of the curve
    let (a, b, c) = ([0.0f32, 0.0], [0.5f32, 1.0], [1.0f32, 0.0]);
    let brute = |p: [f32; 2]| {
        (0..=20000)
            .map(|i| {
                let t = i as f32 / 20000.0;
                let u = 1.0 - t;
                let q = [
                    u * u * a[0] + 2.0 * u * t * b[0] + t * t * c[0],
                    u * u * a[1] + 2.0 * u * t * b[1] + t * t * c[1],
                ];
                (p[0] - q[0]).hypot(p[1] - q[1])
            })
            .fold(f32::INFINITY, f32::min)
    };
    for p in [
        [0.5, 0.5],
        [0.5, 0.49],
        [0.5, 0.2],
        [0.1, 0.3],
        [-0.2, -0.1],
        [1.2, 0.3],
        [0.5, -0.3],
        [0.3, 0.42],
        [0.9, 0.17],
    ] {
        let e = format!(
            "bez(vec({}, {}), vec(0, 0), vec(0.5, 1), vec(1, 0))",
            p[0], p[1]
        );
        near(val(&e), brute(p), 2e-4, &e);
    }
    // straight (control point at the middle, or collinear): a segment
    near(
        val("bez(vec(0.5, 0.3), vec(0, 0), vec(0.5, 0), vec(1, 0))"),
        0.3,
        1e-6,
        "straight",
    );
    near(
        val("bez(vec(1.3, 0.4), vec(0, 0), vec(0.5, 0), vec(1, 0))"),
        0.5,
        1e-6,
        "straight end",
    );
    near(
        val("bez(vec(0.5, 0.3), vec(0, 0), vec(0.2, 0), vec(1, 0))"),
        0.3,
        1e-5,
        "collinear",
    );
}

#[test]
fn shape_directions() {
    // p y down like uv: "up" on the image is -y
    // rot: a bar along +x, turned 90° counter-clockwise on the image, points up
    let bar = |pt: &str| val(&format!("seg(rot({pt}, 90), vec(0, 0), vec(0.3, 0))"));
    let bar30 = |pt: &str| val(&format!("seg(rot({pt}, 30), vec(0, 0), vec(0.3, 0))"));
    near(bar("vec(0, -0.2)"), 0.0, 1e-6, "rot up");
    near(bar("vec(0, 0.2)"), 0.2, 1e-6, "rot not down");
    near(bar("vec(0.2, 0)"), 0.2, 1e-6, "rot not right");
    // 30°: the bar end goes to (cos 30, -sin 30)*0.3 on the image (up and right)
    let t = 30f32.to_radians();
    near(
        bar30(&format!("vec({}, {})", 0.3 * t.cos(), -0.3 * t.sin())),
        0.0,
        1e-5,
        "rot 30",
    );
    assert!(
        bar30(&format!("vec({}, {})", 0.3 * t.cos(), 0.3 * t.sin())) > 0.1,
        "rot 30 not down"
    );
    // rendered: ink above the centre only
    let img = gray(
        "p = uv - 0.5\nbase = fill(seg(rot(p, 90), vec(0, 0), vec(0.3, 0)) - 0.02)",
        64,
    );
    assert!(px(&img, 0.5, 0.3)[0] > 0.9 && px(&img, 0.5, 0.7)[0] < 0.1);
    assert!(px(&img, 0.7, 0.5)[0] < 0.1 && px(&img, 0.3, 0.5)[0] < 0.1);
    // star: a point toward -y (up), a notch toward +y
    let img = gray("p = uv - 0.5\nbase = fill(star(p, 0.4))", 64);
    assert!(px(&img, 0.5, 0.2)[0] > 0.9, "point up");
    assert!(px(&img, 0.5, 0.8)[0] < 0.1, "no point down");
    // radial: a dot drawn once on the up axis repeats n times around the origin
    let dot = |pt: &str| val(&format!("circle(radial({pt}, 4) - vec(0, -0.3), 0.05)"));
    for pt in ["vec(0, -0.3)", "vec(0.3, 0)", "vec(0, 0.3)", "vec(-0.3, 0)"] {
        near(dot(pt), -0.05, 1e-5, pt);
    }
    assert!(dot("vec(0.212, -0.212)") > 0.1, "between two sectors");
    // radial keeps the side: an asymmetric shape is rotated, not mirrored
    let r = "seg(radial(vec(0.1, -0.3), 3), vec(0, -0.3), vec(0.2, -0.3))";
    near(val(r), 0.0, 1e-5, "radial right of the axis");
    let deg120 = 120f32.to_radians();
    let (x, y) = (0.1f32, -0.3f32);
    let (c, s) = (deg120.cos(), deg120.sin());
    // the same point turned 120° about the origin (either way) lands on a copy
    let e = format!(
        "seg(radial(vec({}, {}), 3), vec(0, -0.3), vec(0.2, -0.3))",
        c * x - s * y,
        s * x + c * y
    );
    near(val(&e), 0.0, 1e-5, "radial copy");
}

#[test]
fn shape_masks() {
    for (e, want) in [
        ("fill(-1, soft=0.1)", 1.0),
        ("fill(1, soft=0.1)", 0.0),
        ("fill(0, soft=0.1)", 0.5),
        ("fill(-0.01, 0)", 1.0),
        ("stroke(0, 0.1, soft=0.01)", 1.0),
        ("stroke(0.04, 0.1, soft=0.001)", 1.0),
        ("stroke(-0.06, 0.1, soft=0.001)", 0.0),
        ("stroke(0.05, 0.1, soft=0.01)", 0.5),
        ("bevel(0.1, 0.05)", 0.0),
        ("bevel(0, 0.05)", 0.0),
        ("bevel(-0.025, 0.05)", 0.5),
        ("bevel(-0.2, 0.05)", 1.0),
        ("glow(-0.1, 0.2)", 1.0),
        ("glow(0, 0.2)", 1.0),
        ("glow(0.1, 0.2)", 0.5),
        ("glow(0.3, 0.2)", 0.0),
    ] {
        near(val(e), want, 1e-5, e);
    }
    // every mask stays in 0..1 over a whole image
    for m in ["fill(d)", "stroke(d, 0.2)", "bevel(d, 0.1)", "glow(d, 0.2)"] {
        let img = gray(
            &format!("p = (uv - 0.5)*3\nd = star(p, 1.2)\nbase = {m}"),
            48,
        );
        let (lo, hi) = img
            .base
            .iter()
            .fold((1f32, 0f32), |(l, h), p| (l.min(p[0]), h.max(p[0])));
        assert!(lo == 0.0 && hi == 1.0, "{m}: {lo}..{hi}");
    }
}

/// Pixels of the 10% → 90% transition of `img` (grey) across the edges met along the row
/// (`horiz`) or the column through the image centre: the count of pixels strictly between
/// 0.1 and 0.9 for each of the two edges (left/top, right/bottom of a centred disc).
fn ramp_px(img: &crate::output::Images, horiz: bool) -> [usize; 2] {
    let r = img.res as usize;
    let f = |i: usize| {
        let (x, y) = if horiz { (i, r / 2) } else { (r / 2, i) };
        img.base[y * r + x][0]
    };
    let mid = |i: &usize| (0.1..=0.9).contains(&f(*i)) && f(*i) != 0.1 && f(*i) != 0.9;
    let n0 = (0..r / 2).filter(mid).count();
    let n1 = (r / 2..r).filter(mid).count();
    // each half holds one edge, inside to outside
    assert!(
        f(r / 2) > 0.9 && f(0) < 0.1 && f(r - 1) < 0.1,
        "not a centred disc"
    );
    [n0, n1]
}

#[test]
fn shape_fill_antialias_one_pixel() {
    let res = 256;
    let set = [("aspect".to_string(), Value::Num(1.5))];
    for (what, src) in [
        ("p = uv", "d = circle(uv - 0.5, 0.3)"),
        ("p = uv*8", "p = uv*8\nd = circle(p - 4, 2.4)"),
        (
            "aspect",
            "p = (uv - 0.5)*vec(aspect, 1)\nd = circle(p, 0.3)",
        ),
        ("rotated", "p = rot((uv - 0.5)*5, 30)\nd = circle(p, 1.5)"),
        ("radial", "p = radial((uv - 0.5)*5, 6)\nd = circle(p, 1.5)"),
        ("scaled d", "d = circle((uv - 0.5)*0.1, 0.03)*20"),
        (
            "cell",
            "p = vec(fract(uv.x*2) - 0.5, mod(uv.y*2, 1) - 0.5)*4\nd = circle(p, 1)",
        ),
        ("grid", "g = grid(uv, 2, 2)\nd = circle(g.local - 0.5, 0.3)"),
        (
            "union",
            "p = (uv - 0.5)*4\nd = min(circle(p - vec(9, 9), 1), smin(circle(p, 1.2), 5 + p.x))",
        ),
        (
            "abs",
            "p = abs((uv - 0.5)*4)\nd = circle(p - vec(0, 0), 1.2)",
        ),
        ("length", "p = uv*8\nd = length(p - 4) - 2.4"),
        (
            "def",
            "def sd(p, r) = length(p) - r\nd = sd((uv - 0.5)*8, 2.4)",
        ),
        (
            "sel",
            "p = (uv - 0.5)*4\nd = sel(floor(uv.x*0.5), circle(p, 1.2), rect(p, 1))",
        ),
    ] {
        let c = compile_with(&parse(&format!("{src}\nbase = fill(d)")).unwrap(), 1, &set).unwrap();
        let img = render(&c, res, 1);
        // the cell / grid circles sit in the top-left quarter: measure there
        let img = if what == "cell" || what == "grid" {
            let h = res as usize / 2;
            crate::output::Images {
                res: h as u32,
                base: (0..h * h)
                    .map(|i| img.base[(i / h) * res as usize + i % h])
                    .collect(),
                ..img
            }
        } else {
            img
        };
        for horiz in [true, false] {
            let w = ramp_px(&img, horiz);
            assert!(
                w.iter().all(|n| (1..=2).contains(n)),
                "{what} ({}): 10-90% over {w:?} px",
                if horiz { "x" } else { "y" }
            );
        }
    }
    // an explicit soft overrides (here ±4 px at res 256 in uv units: 10-90% over ~5 px)
    let img = gray("base = fill(circle(uv - 0.5, 0.3), soft=4/256)", res);
    let w = ramp_px(&img, true);
    assert!(w.iter().all(|n| (4..=6).contains(n)), "soft=: {w:?}");
    // stroke: a ring, each of its 4 edges along the row ~1 px
    let img = gray("p = uv*8\nbase = stroke(circle(p - 4, 2), 1)", res);
    let r = res as usize;
    let row: Vec<f32> = (0..r).map(|x| img.base[r / 2 * r + x][0]).collect();
    let mid = row.iter().filter(|v| **v > 0.1 && **v < 0.9).count();
    assert!((4..=8).contains(&mid), "stroke: {mid}");
}

#[test]
fn shape_errors() {
    let e = fails("x = 1\nbase = poly(uv, vec(0,0), vec(1,0), uv)");
    assert!(
        e.contains("line 2") && e.contains("vertex 3 must be a constant vec2"),
        "{e}"
    );
    let e = fails("base = poly(uv, vec(0,0), 0.5, vec(1,1))");
    assert!(e.contains("vertex 2") && e.contains("float"), "{e}");
    let e = fails("base = poly(uv, vec(0,0), vec(1,0))");
    assert!(e.contains("3 to 64 vertices") && e.contains("got 2"), "{e}");
    let many: Vec<String> = (0..65)
        .map(|i| format!("vec({}, 0.5)", i as f32 / 65.0))
        .collect();
    let e = fails(&format!("base = poly(uv, {})", many.join(", ")));
    assert!(e.contains("got 65"), "{e}");
    let ok: Vec<String> = (0..64)
        .map(|i| {
            let a = i as f32 / 64.0 * std::f32::consts::TAU;
            format!("vec({}, {})", 0.3 * a.cos(), 0.3 * a.sin())
        })
        .collect();
    let img = gray(
        &format!("base = fill(poly(uv - 0.5, {}))", ok.join(", ")),
        32,
    );
    assert!(px(&img, 0.5, 0.5)[0] == 1.0 && px(&img, 0.02, 0.02)[0] == 0.0);
    let e = fails("x = 1\nbase = circle(0.5, 0.2)");
    assert!(
        e.contains("line 2") && e.contains("circle: 'p' must be a vec2, got float"),
        "{e}"
    );
    let e = fails("base = fill(uv)");
    assert!(e.contains("'d' must be a float, got vec2"), "{e}");
    let e = fails("base = fill(circle(uv, 0.2), sof=0.1)");
    assert!(
        e.contains("unknown argument 'sof'") && e.contains("did you mean 'soft'"),
        "{e}"
    );
    let e = fails("base = fill(circle(uv, 0.2), soft=uv.x)");
    assert!(e.contains("'soft' must be a constant"), "{e}");
    let e = fails("base = circel(uv, 0.2)");
    assert!(e.contains("did you mean 'circle'"), "{e}");
    let e = fails("base = stroke(circle(uv, 0.2))");
    assert!(
        e.contains("missing argument 'w'") && e.contains("stroke(d, w, soft=)"),
        "{e}"
    );
    let e = fails("base = seg(uv, vec(0,0), vec(1,0), vec(2,0))");
    assert!(e.contains("too many arguments"), "{e}");
    let e = fails("base = star(uv, 0.3, n=1)");
    assert!(e.contains("'n' must be 2 to 64"), "{e}");
    let e = fails("base = radial(uv, uv.x)");
    assert!(e.contains("'n' must be a constant"), "{e}");
    // the names are not reserved: a def or a variable of the same name still works
    let own = gray("def fill(d) = 1 - smoothstep(-0.008, 0.008, d)\nglow = 0.25\nbase = fill(length(uv - 0.5) - 0.2) * glow", 16);
    near(px(&own, 0.5, 0.5)[0], 0.25, 1e-6, "def fill");
}

#[test]
fn shapes_on_demand_and_text_flow() {
    // a shape in one sel choice is computed only where it is picked, and matches the
    // eager result
    let src = "p = (uv - 0.5)*4\na = fill(star(p, 1.5))\nb = stroke(circle(p, 1), 0.2)\nbase = sel(floor(uv.x*2), a, b)";
    let c = build(src, 1).unwrap();
    assert!(c.lazy.iter().filter(|&&l| l).count() >= 2, "{:?}", c.lazy);
    let lazy = render(&c, 48, 1);
    let eager = gray(
        "p = (uv - 0.5)*4\nbase = sel(floor(uv.x*2), fill(star(p, 1.5)), stroke(circle(p, 1), 0.2))",
        48,
    );
    assert!(lazy.base == eager.base);
    // a constant shape folds; an automatic edge does not (it depends on the resolution)
    let c = build("d = circle(vec(0.1, 0), 0.3)\nbase = fill(d)", 1).unwrap();
    assert!(matches!(c.stmts[0].1, super::N::Const(_)));
    assert!(!matches!(c.stmts[1].1, super::N::Const(_)));
    near(render(&c, 8, 1).base[0][0], 1.0, 0.0, "deep inside");
    // text drawn inside a shape's coordinate still counts for legibility
    let c = build(
        "t = text(\"A\", size=0.3)\nbase = fill(circle(uv - 0.5, 0.2) - t)",
        1,
    )
    .unwrap();
    render(&c, 64, 1);
    assert!(c.text_px(64).is_some());
}

/// Block defs: locals in order, a record returned, its fields read with `.`.
#[test]
fn block_defs_return_records() {
    let src = "def f(p, k=2) =\n  a = p.x*k\n  b = a + 1\n  return {a, b, s=a*b}\n\
               r = f(vec(0.25, 0))\nbase = rgb(r.s)";
    near(val_src(src), 0.75, 1e-6, "record field");
    // locals do not leak, and the caller's names survive the call
    let src = "a = 0.125\ndef f(x) =\n  a = x*2\n  return {a}\nr = f(0.25)\nbase = rgb(a + r.a)";
    near(val_src(src), 0.625, 1e-6, "scoping");
    // a field read straight from the call, a record passed to a def
    near(
        val_src(
            "def f(x) =\n  return {y=x+1}\ndef g(r) = r.y*2\nbase = rgb(g(f(0.25))/10 + f(0).y*0)",
        ),
        0.25,
        1e-6,
        "record argument",
    );
    // one-line defs still work, and records are checked
    near(
        val_src("def f(x) = x/2\nbase = rgb(f(0.5))"),
        0.25,
        1e-6,
        "one-line def",
    );
    // a def returning another def's record, directly or through a local
    let src =
        "def f(x) =\n  return {y=x+1}\ndef g(x) = f(x*2)\ndef h(x) =\n  r = g(x)\n  return r\n";
    near(
        val_src(&format!("{src}base = rgb(h(0.25).y/2)")),
        0.75,
        1e-6,
        "forwarded record",
    );
    // a def sees the program's names, not those of the def calling it
    let src = "a = 3\ndef f(x) = x + a\ndef g(a) = f(1) + a\nbase = rgb(g(10)/100)";
    near(val_src(src), 0.14, 1e-6, "lexical scope");
    let src =
        "a = 3\ndef f(x) = x + a\ndef g(a) =\n  a = a*2\n  return {y=f(1)}\nbase = rgb(g(10).y/10)";
    near(
        val_src(src),
        0.4,
        1e-6,
        "a local rebinding a parameter stays hidden",
    );
    for (src, msg) in [
        (
            "def f(x) =\n  return {a=x}\nr = f(1)\nbase = rgb(r)",
            "is a record",
        ),
        (
            "def f(x) =\n  return {a=x}\nbase = rgb(f(1).b)",
            "unknown field 'b' (fields: a)",
        ),
        ("def f(x) =\n  y = x\nbase = rgb(1)", "missing `return"),
        (
            "def f(x) =\n  y = x\n  base = 1\n  rgb(1)",
            "expected `name = expression`",
        ),
        ("base = rgb({a=1})", "read one of its fields"),
        (
            "def f(uv) = uv\nbase = rgb(f(1))",
            "parameter 'uv' is reserved",
        ),
        (
            "def f(x) =\n  uv = x\n  return {a=uv}\nbase = rgb(f(1).a)",
            "reserved",
        ),
    ] {
        let e = fails(src);
        assert!(e.contains(msg), "{src}: {e}");
    }
}

/// `use "name"` imports the defs of a built-in library; unread fields stay uncomputed.
#[test]
fn use_imports_library_defs() {
    let wood = "use \"wood\"\nsize 64 tile\nscale 4\nw = flatsawn(pos)\nbase = rgb(w.ring)";
    let r = seam_ratio(wood);
    assert!(r < 2.5, "wood: seam {r}");
    let ring = build(wood, 1).unwrap();
    let all = build(&wood.replace("w.ring", "w.ring*w.pore*w.knot"), 1).unwrap();
    let skipped = |c: &crate::Compiled| c.lazy.iter().filter(|&&l| l).count();
    assert!(
        skipped(&ring) > skipped(&all),
        "unread fields are not computed"
    );
    let r = seam_ratio("use \"weave\"\nsize 64 tile\nscale 30\nbase = rgb(twill(pos).h)");
    assert!(r < 2.5, "twill: seam {r}");
    let e = fails("use \"nope\"\nbase = rgb(1)");
    assert!(e.contains("wood") && e.contains("weave"), "{e}");
    // the importer's own def wins over the library's
    near(
        val_src("def flatsawn(p) = 0.5\nuse \"wood\"\nbase = rgb(flatsawn(uv))"),
        0.5,
        1e-6,
        "own def",
    );
}

/// A non-finite value is 0 in a blur (not a black image); passes are bounded.
#[test]
fn blur_ignores_inf_and_passes_are_bounded() {
    let inf = gray(
        "x = sel(uv.x*32, 1/(uv.x*0), 0.5)\nbase = rgb(blur(x, r=0.2))",
        32,
    );
    let mid = inf.base[16 * 32 + 16][0];
    assert!(
        mid > 0.4 && mid < 0.6,
        "a single inf does not blacken the blur: {mid}"
    );
    let mut src = String::new();
    for i in 0..17 {
        src += &format!("b{i} = blur(uv.x, r=0.01)\n");
    }
    src += "base = rgb(b0)";
    assert!(fails(&src).contains("too many blur/grad passes"));
}

/// A variable no one reads, named like an output, is reported (the texture still builds).
#[test]
fn unread_outputs_warn() {
    let c = build(
        "base = rgb(0.5)\nheigth = uv.x\nclearcoat = 1\ntmp = 2\nband = 1\nrough = band",
        1,
    )
    .unwrap();
    assert_eq!(c.warnings.len(), 2, "{:?}", c.warnings);
    assert!(c.warnings[0].contains("did you mean 'height'"));
    assert!(c.warnings[1].contains("not an output"));
}

/// Mesh inputs: read after the program's own names, refused with tile, blur or grad.
#[test]
fn mesh_inputs_compile() {
    let c = build(
        "base = rgb(wpos.z + fid + iid + edge + curv + n.z + fpos.x)",
        1,
    )
    .unwrap();
    assert!(c.uses_mesh);
    // the ball and glaze recipes of the mesh topic compile
    build(
        "seam = 1 - smoothstep(0.01, 0.02, min(abs(n.x), abs(n.z)))\n\
         g = sel(fract(atan2(n.y, n.x)/6.283)*6, #e33, #fff, #36c, #fff, #fc3, #fff)\n\
         glaze = smoothstep(0.1, 0.11, wpos.z + 0.005*fbm(wpos*40))\n\
         base = mix(mix(#b08a68, #2f5d7c, glaze), g, 0.5)*(1 - seam)\nrough = 0.1\ncoat = 1",
        1,
    )
    .unwrap();
    // a variable named like an input shadows it
    assert!(
        !build("n = 2\nedge = 0.5\nbase = rgb(n*edge)", 1)
            .unwrap()
            .uses_mesh
    );
    assert!(fails("size 64 tile\nbase = rgb(fid)").contains("cannot read it"));
    assert!(fails("b = blur(uv.x)\nbase = rgb(fid*b)").contains("blur() or grad()"));
    assert!(
        fails("f = fid\nbase = rgb(blur(f))").contains("cannot be combined with the mesh inputs")
    );
}

/// `rosettes(vec3)` draws on the surface: mesh mode, never with `tile`.
#[test]
fn rosettes_on_the_surface() {
    let c = build(
        "r = rosettes(wpos*14, flecks=0.3)\nbase = rgb(max(r.ring, r.spot) + r.inner + r.d*0.1)",
        1,
    )
    .unwrap();
    assert!(c.uses_mesh);
    assert!(fails("size 64 tile\nbase = rgb(rosettes(wpos*4).ring)").contains("a `tile` texture cannot"));
    // the 2D form still tiles
    assert!(
        !build("base = rgb(rosettes(pos*5).ring)", 1)
            .unwrap()
            .uses_mesh
    );
}

/// `voronoi(vec3)`: 3D cells on the surface (wpos), mesh mode, never with `tile`.
#[test]
fn voronoi_of_a_vec3_is_3d_cells() {
    let c = build(
        "v = voronoi(wpos*8)\nbase = rgb(v.id*smoothstep(0, 0.05, v.edge))",
        1,
    )
    .unwrap();
    assert!(c.uses_mesh);
    assert!(fails("size 64 tile\nbase = rgb(voronoi(wpos*4).f1)").contains("a `tile` texture cannot"));
    assert!(!build("base = rgb(voronoi(pos*5).f1)", 1).unwrap().uses_mesh);
}

#[test]
fn strands_panels_and_dense_scatter_cover() {
    // mean of a field over a 64 px tile
    let mean = |e: &str| {
        let img = gray(&format!("size 64 tile\nbase = rgb(clamp({e}, 0, 1))"), 64);
        img.base.iter().map(|p| p[0]).sum::<f32>() / img.base.len() as f32
    };
    // strands: a fur coat, mostly covered, deeper with more strands per cell
    let (a, b) = (
        mean("strands(pos*10, width=0.3, n=1).mask"),
        mean("strands(pos*10, width=0.3, n=4).mask"),
    );
    assert!(a > 0.3 && b > a, "{a} {b}");
    // panels: plates with thin seams, ids spread over 0..1, deeper levels cut smaller panels
    let m = mean("panels(pos*3, gap=0.04).mask");
    assert!(m > 0.7 && m < 0.99, "{m}");
    let id = mean("panels(pos*3).id");
    assert!((id - 0.5).abs() < 0.2, "{id}");
    let (s1, s5) = (
        mean("panels(pos*3, depth=1).size.x"),
        mean("panels(pos*3, depth=5).size.x"),
    );
    assert!(s5 < s1, "{s1} {s5}");
    // scatter: more spots per cell cover more; clusters leave bare patches
    let (one, three) = (
        mean("scatter(pos*6, size=0.8).mask"),
        mean("scatter(pos*6, size=0.8, n=3).mask"),
    );
    assert!(three > one + 0.1, "{one} {three}");
    // stacked spots keep whole ellipses: a spot's mask never cuts another's inside its own
    let whole = mean("scatter(pos*6, size=1, n=3, aspect=0.3).mask");
    assert!(whole > 0.2, "{whole}");
}

#[test]
fn output_names_used_as_helpers_are_explained() {
    let e = fails("size 16\ncoat = vec(1, 2)\nbase = rgb(coat.x)");
    assert!(e.contains("line 2") && e.contains("output name"), "{e}");
    let e = fails("size 16\nsheen = voronoi(pos)\nbase = rgb(sheen.f1)");
    assert!(e.contains("line 2") && e.contains("output name"), "{e}");
    let c = build("size 16\nsheen = 0.3\nbase = rgb(sheen)", 1).unwrap();
    assert!(
        c.warnings
            .iter()
            .any(|w| w.contains("'sheen' is an output")),
        "{:?}",
        c.warnings
    );
}

#[test]
fn vtx_corners_shared_flow_and_cell_lookups_tile() {
    // .vtx: 0 at the corners of a cell, never above the distance to its centre
    let c = gray(
        "size 64 tile\nv = voronoi(pos*5)\nbase = rgb(step(v.edge - 0.001, v.vtx))",
        64,
    );
    assert!(
        c.base.iter().all(|p| p[0] == 1.0),
        "a corner is never nearer than the border"
    );
    let m = gray("size 64 tile\nbase = rgb(clamp(voronoi(pos*5).vtx))", 64);
    let lo = m.base.iter().filter(|p| p[0] < 0.03).count();
    assert!(lo > 20 && lo < 64 * 64 / 4, "{lo}");
    let r = seam_ratio("size 64 tile\nbase = rgb(clamp(voronoi(pos*5).vtx*3))");
    assert!(r < 2.5, "vtx seam {r}");
    // a noise of the cell centre repeats with the tile
    let r =
        seam_ratio("size 64 tile\nv = voronoi(pos*6)\nbase = rgb(clamp(fbm(v.cell*0.7) + v.edge))");
    assert!(r < 2.5, "cell lookup seam {r}");
    // strands of different scales share the flow of their `field`
    let dir = |src: &str| {
        gray(src, 64)
            .base
            .iter()
            .map(|p| p[0])
            .collect::<Vec<f32>>()
    };
    let a = dir("size 64 tile\nbase = rgb(strands(pos*8, flow=1, freq=2).mask)");
    let b = dir("size 64 tile\nbase = rgb(strands(pos*8, flow=1, freq=2, field=3).mask)");
    assert!(a != b, "another field bends another way");
}

#[test]
fn irregular_warp_and_shared_seeds_tile() {
    // irregular bands repeat with the tile
    let r = seam_ratio("size 64 tile\nbase = rgb(stripes(irregular(pos.x*6, amount=1)))");
    assert!(r < 2.5, "irregular seam {r}");
    // warp(uv) keeps the coordinate's frequency: no warning
    let c = build("size 64 tile\nbase = rgb(fbm(warp(uv, amount=0.2)*4))", 1).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let r = seam_ratio("size 64 tile\nbase = rgb(fbm(warp(uv, amount=0.2)*4))");
    assert!(r < 2.5, "warp seam {r}");
    // the same seed= gives the same cells; .center is .cell
    let same = gray(
        "size 64 tile\nbase = rgb(abs(voronoi(pos*5, seed=3).id - voronoi(pos*5, seed=3).id))",
        64,
    );
    assert!(same.base.iter().all(|p| p[0] == 0.0));
    let diff = gray(
        "size 64 tile\nbase = rgb(abs(voronoi(pos*5).id - voronoi(pos*5).id))",
        64,
    );
    assert!(diff.base.iter().any(|p| p[0] > 0.0));
    let c = gray(
        "size 64 tile\nv = voronoi(pos*5)\nbase = rgb(length(v.center - v.cell))",
        64,
    );
    assert!(c.base.iter().all(|p| p[0] == 0.0));
}

#[test]
fn strings_escape_quotes_and_every_key_has_a_glyph() {
    // `\"` and `\\` inside a string; `;` and `#` stay in it
    let a = gray("size 64\nbase = rgb(text(\"a\\\"b;#\\\\\", size=0.3))", 64);
    let b = gray("size 64\nbase = rgb(text(\"a?b??\", size=0.3))", 64);
    assert!(
        a.base != b.base,
        "the quote and the backslash are drawn, not '?'"
    );
    assert!(build("size 16\nbase = rgb(text(\"[{|}]~^`@\", size=0.3))", 1).is_ok());
}

#[test]
fn shadow_falls_along_dir_for_len_per_unit_of_height() {
    // a wall of height 1 (u 0.4..0.5): its shadow falls to +u, 0.2 long
    let wall = "h = step(0.4, uv.x)*step(uv.x, 0.5)*step(0.3, uv.y)*step(uv.y, 0.7)";
    let img = gray(
        &format!("size 64\n{wall}\nbase = rgb(shadow(h, vec(1,0), len=0.2))"),
        128,
    );
    for (u, want) in [
        (0.55, 1.0),
        (0.65, 1.0),
        (0.75, 0.0),
        (0.35, 0.0),
        (0.45, 0.0),
    ] {
        let v = px(&img, u, 0.5)[0];
        assert!((v - want).abs() < 0.05, "u={u}: {v}");
    }
    assert!(px(&img, 0.6, 0.85)[0] < 0.05, "beside the wall: lit");
    // a tile casts across its border
    let img = gray(
        "size 64 tile\nh = step(0.9, uv.x)*step(0.3, uv.y)*step(uv.y, 0.7)\nbase = rgb(shadow(h, dir=vec(1,0), len=0.2))",
        128,
    );
    assert!(px(&img, 0.05, 0.5)[0] > 0.95, "wraps");
    assert!(fails("size 64\nbase = rgb(shadow(uv.x, dir=vec(0,0)))").contains("zero"));
    assert!(fails("size 64\nbase = rgb(shadow(uv.x, len=uv.y))").contains("constant"));
}

#[test]
fn rosettes_tile_and_draw_each_animal() {
    for e in [
        "rosettes(pos*5).ring",
        "rosettes(pos.yx*vec(4, 6), dots=2).spot*4",
        "rosettes(pos*6, open=0).inner",
        "rosettes(pos*5, gap=0.1).patch",
        "rosettes(pos*5).d*0.5",
    ] {
        let r = seam_ratio(&format!("size 64 tile\nbase = rgb(clamp({e}, 0, 1))"));
        assert!(r < 2.5, "{e}: seam {r}");
    }
    let mean = |e: &str| {
        let img = gray(&format!("size 128 tile\nbase = rgb(clamp({e}, 0, 1))"), 128);
        img.base.iter().map(|p| p[0]).sum::<f32>() / img.base.len() as f32
    };
    // leopard: a broken ring around a larger heart; a closed ring covers more
    let (ring, inner) = (mean("rosettes(pos*5).ring"), mean("rosettes(pos*5).inner"));
    assert!(ring > 0.04 && ring < 0.3 && inner > ring, "{ring} {inner}");
    assert!(mean("rosettes(pos*5, open=0).ring") > ring);
    // solid spots and flecks by default; jaguar dots only with dots=
    let plain = "rosettes(pos*5, solo=0, flecks=0";
    assert_eq!(mean(&format!("{plain}).spot")), 0.0);
    let spot = mean("rosettes(pos*5).spot");
    assert!(spot > 0.005 && spot < ring, "{spot}");
    let dots = mean(&format!("{plain}, dots=2).spot"));
    assert!(dots > 0.005 && dots < ring, "{dots}");
    // giraffe: patches with thin borders
    let patch = mean("rosettes(pos*5, gap=0.08).patch");
    assert!(patch > 0.6 && patch < 0.95, "{patch}");
    let id = mean("rosettes(pos*5).id");
    assert!((id - 0.5).abs() < 0.2, "{id}");
}

/// A pattern of a hair's root repeats with the tile, as one of a cell centre does.
#[test]
fn strands_root_tiles_like_a_centre() {
    for e in [
        "voronoi(strands(pos*12, len=2, width=0.8).root*0.25).id",
        "fbm(strands(pos.yx*vec(8, 12), width=0.8).root*0.3)",
    ] {
        let r = seam_ratio(&format!("size 64 tile\nbase = rgb(clamp({e}, 0, 1))"));
        assert!(r < 2.5, "{e}: seam {r}");
    }
}

#[test]
fn stitches_draw_threads_and_needle_holes() {
    let mean = |e: &str| {
        let img = gray(&format!("size 128\nbase = rgb(clamp({e}, 0, 1))"), 128);
        img.base.iter().map(|p| p[0]).sum::<f32>() / img.base.len() as f32
    };
    // a row across the middle: 10 stitches, 0.06 wide band
    let at = "vec(pos.x, pos.y - 0.5)";
    let thread = mean(&format!(
        "stitches({at}, pitch=0.1, width=0.03, hole=0.012).thread"
    ));
    let hole = mean(&format!(
        "stitches({at}, pitch=0.1, width=0.03, hole=0.012).hole"
    ));
    assert!(thread > 0.01 && thread < 0.05, "thread {thread}");
    assert!(hole > 0.001 && hole < thread, "hole {hole}");
    // shorter stitches cover less; len=0 leaves only holes
    assert!(
        mean(&format!(
            "stitches({at}, pitch=0.1, width=0.03, len=0.3).thread"
        )) < thread
    );
    assert_eq!(
        mean(&format!("stitches({at}, pitch=0.1, len=0).thread")),
        0.0
    );
    assert!(mean(&format!("stitches({at}, pitch=0.1, len=0, hole=0.02).hole")) > 0.005);
    // the height is rounded: under the mask, above zero
    let h = mean(&format!("stitches({at}, pitch=0.1, width=0.03).h"));
    assert!(h > 0.3 * thread && h < thread, "h {h} thread {thread}");
}

/// Every fenced recipe of the pages authors copy from (SPEC.md, `--spec nature`) compiles, so
/// the docs cannot drift from the language.
#[test]
fn spec_recipes_compile() {
    for (page, min) in [(crate::SPEC, 1), (crate::SPEC_NATURE, 10)] {
        let blocks: Vec<&str> = page.split("```").skip(1).step_by(2).collect();
        assert!(blocks.len() >= min, "{} fenced recipes, expected {min}", blocks.len());
        for b in blocks {
            if let Err(e) = build(b, 1) {
                panic!("recipe does not compile: {e}\n{b}");
            }
        }
    }
}
