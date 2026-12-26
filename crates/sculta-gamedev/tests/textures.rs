//! The compiled file has the script's real size, every copy, and pictures the right way up.
#![allow(clippy::unwrap_used, reason = "a failed setup step should stop the test")]

use sculta_core::import::read_glb_bytes;
use sculta_core::PolyMesh;
use sculta_gamedev::{
    audit_game_scene, bake_pbr_maps, compile_game_scene, merge_scene_in_meters, split_kit_scene, CompileOptions, Files, GameEngine,
    LoadedGameInput, QaOptions, SplitKitOptions,
};
use sculta_texture::glb::Glb;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scene(script: &str) -> sculta_core::Scene {
    match sculta_gamedev::load_game_bytes(script.as_bytes(), "sculta", &Files::default()).unwrap() {
        LoadedGameInput::Scene(s) => s,
        LoadedGameInput::Mesh(_) => panic!("a script gives a scene"),
    }
}

fn options() -> CompileOptions {
    let mut opts = CompileOptions::for_engine(GameEngine::Godot, "prop");
    opts.collider = None;
    opts
}

fn compiled(script: &str) -> PolyMesh {
    read_glb_bytes(&compile_game_scene(&scene(script), &options()).unwrap().glb).unwrap()
}

#[test]
fn a_script_in_millimetres_keeps_its_real_size() {
    let size = compiled("units(\"mm\")\na = box(1000, 2000, 500)").aabb().size();
    assert!((size.x - 1.0).abs() < 1e-6 && (size.y - 2.0).abs() < 1e-6, "{size:?}");

    let small = scene("units(\"mm\")\na = box(100, 100, 100)");
    let report = audit_game_scene(&small, &QaOptions::for_engine(GameEngine::Godot)).unwrap();
    let scale = report.checks.iter().find(|c| c.id.contains("scale")).unwrap();
    assert!(!scale.summary.contains("100."), "{}", scale.summary);
}

#[test]
fn copies_are_kept() {
    let mesh = compiled("a = box(1, 1, 1)\ninst(a, at=[(3, 0, 0), (6, 0, 0)])");
    assert_eq!(mesh.faces.len(), 36);
    assert!((mesh.aabb().size().x - 7.0).abs() < 1e-6);
}

#[test]
fn split_parts_keep_their_real_size() {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gamedev_split_units");
    let opts = SplitKitOptions {
        compile_template: options(),
        jobs: 1,
        emit_tscn: false,
        emit_manifest: false,
        files: Files::default(),
    };
    split_kit_scene(&scene("units(\"cm\")\na = box(100, 100, 100)"), &out, &opts).unwrap();
    let mesh = read_glb_bytes(&std::fs::read(out.join("a.glb")).unwrap()).unwrap();
    assert!((mesh.aabb().size().x - 1.0).abs() < 1e-6);
}

#[test]
fn a_picture_on_a_wall_is_the_right_way_up() {
    let mesh = compiled("a = box(1, 1, 2)");
    let mut walls = 0;
    for (fi, face) in mesh.faces.iter().enumerate() {
        if mesh.face_normal(fi).z.abs() > 0.5 {
            continue;
        }
        walls += 1;
        for (a, &va) in face.verts.iter().enumerate() {
            for (b, &vb) in face.verts.iter().enumerate() {
                if mesh.verts[va].z > mesh.verts[vb].z + 0.1 {
                    assert!(face.uvs[a][1] > face.uvs[b][1], "face {fi}: the picture's top is at the bottom");
                }
            }
        }
    }
    assert_eq!(walls, 8);
}

/// Without a texture set the file still promises usable tangents, for a picture added later.
#[test]
fn bumps_face_the_way_sculta_texture_has_them() {
    let built = compile_game_scene(&scene("a = box(1, 1, 2)\nb = sphere(0.7) | move(3, 0, 0)"), &options()).unwrap();
    let glb = Glb::parse(&built.glb).unwrap();
    let prim = &glb.json["meshes"][0]["primitives"][0];
    let at = |name: &str| prim["attributes"][name].as_u64().unwrap() as usize;
    let want = sculta_texture::glb::compute_tangents(
        &glb.read_floats(at("POSITION"), 3).unwrap(),
        &glb.read_floats(at("NORMAL"), 3).unwrap(),
        &glb.read_floats(at("TEXCOORD_0"), 2).unwrap(),
        &glb.read_indices(prim["indices"].as_u64().unwrap() as usize).unwrap(),
    );
    let got = glb.read_floats(at("TANGENT"), 4).unwrap();
    for (i, (g, w)) in got.chunks(4).zip(want.chunks(4)).enumerate() {
        let along: f32 = (0..3).map(|k| g[k] * w[k]).sum();
        assert!(along > 0.8 && g[3] == w[3], "vertex {i}: {g:?}, expected {w:?}");
    }
}

#[test]
fn baked_bumps_have_green_pointing_up_the_picture() {
    let mesh = |script: &str| merge_scene_in_meters(&scene(script)).unwrap();
    let low = mesh("a = box(1, 1, 0.2)");
    // Only the top face is on the picture: X to the right, Y up it.
    let uvs: Vec<Vec<[f32; 2]>> = low.faces.iter().enumerate().map(|(fi, f)| {
        let top = low.face_normal(fi).z > 0.5;
        f.verts.iter().map(|&v| {
            let p = low.verts[v];
            if top { [(p.x + 0.5) as f32, (0.5 - p.y) as f32] } else { [0.0, 0.0] }
        }).collect()
    }).collect();
    for (tilt, leans_up) in [(-20, true), (20, false)] {
        let high = mesh(&format!("a = box(1, 1, 0.2) | rotate({tilt}, 0, 0)"));
        let top = (0..high.faces.len()).map(|fi| high.face_normal(fi)).find(|n| n.z > 0.5).unwrap();
        assert_eq!(top.y > 0.0, leans_up);
        let baked = bake_pbr_maps(&low, &uvs, &high, 64).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(&baked.normal_png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        let green = pixels[32 * info.line_size + 32 * info.color_type.samples() + 1];
        assert_eq!(green > 128, leans_up, "tilt {tilt}: green {green}");
    }
}

/// A folder with `crate.sculta` (a millimetre box), `set.json` and the pictures it names.
fn textured(name: &str, set: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sculta-texture/tests/fixtures");
    for picture in ["base.png", "normal.png"] {
        std::fs::copy(fixtures.join(picture), dir.join(picture)).unwrap();
    }
    let script = "units(\"mm\")\na = box(1000, 1000, 1000) | mat(\"wood\", color=(1,1,1))\nb = sphere(300) | move(0, 0, 900) | mat(\"plain\")";
    std::fs::write(dir.join("crate.sculta"), script).unwrap();
    std::fs::write(dir.join("set.json"), set).unwrap();
    dir
}

fn run(dir: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sculta-gamedev"))
        .args(["compile", "crate.sculta", "--out", "out.glb", "--textures", "set.json", "--root", "."])
        .args(extra)
        .current_dir(dir)
        .output()
        .unwrap()
}

const WOOD: &str = r#"{"materials":{"wood":{"base":"base.png","normal":"normal.png","tile":500}}}"#;

#[test]
fn every_detail_level_carries_the_pictures() {
    let dir = textured("gamedev_textures", WOOD);
    let done = run(&dir, &["--lods", "0.5"]);
    assert!(done.status.success(), "{done:?}");
    let glb = Glb::parse(&std::fs::read(dir.join("out.glb")).unwrap()).unwrap();
    assert_eq!(glb.json["images"].as_array().unwrap().len(), 2);
    let materials = glb.json["materials"].as_array().unwrap();
    let wood = materials.iter().position(|m| m["name"] == "wood").unwrap();
    assert!(materials[wood]["pbrMetallicRoughness"]["baseColorTexture"].is_object());
    let mut levels = 0;
    for mesh in glb.json["meshes"].as_array().unwrap() {
        for prim in mesh["primitives"].as_array().unwrap() {
            let textured = prim["material"] == wood;
            assert_eq!(prim["attributes"]["TANGENT"].is_u64(), textured, "{prim}");
            levels += usize::from(textured);
        }
    }
    assert_eq!(levels, 2);

    // tile is 500 mm, so a 1 m wall shows the picture twice.
    let first = &glb.json["meshes"][0]["primitives"];
    let prim = first.as_array().unwrap().iter().find(|p| p["material"] == wood).unwrap();
    let uv = glb.read_floats(prim["attributes"]["TEXCOORD_0"].as_u64().unwrap() as usize, 2).unwrap();
    let us: Vec<f32> = uv.chunks(2).map(|c| c[0]).collect();
    let span = us.iter().copied().fold(f32::MIN, f32::max) - us.iter().copied().fold(f32::MAX, f32::min);
    assert!((span - 2.0).abs() < 1e-4, "{span}");
}

#[test]
fn choices_that_would_lose_the_pictures_are_refused() {
    let dir = textured("gamedev_textures_refused", WOOD);
    for extra in [
        &["--bake-maps", "64"][..],
        &["--palette-uv"],
        &["--trim-sheet", "ultimate"],
        &["--uv0-mode", "atlas"],
        &["--quantize"],
        &["--variant", "Red=wood:1,0,0"],
    ] {
        let done = run(&dir, extra);
        let text = String::from_utf8_lossy(&done.stderr);
        assert!(!done.status.success() && text.contains("--textures"), "{extra:?}: {text}");
        assert!(!dir.join("out.glb").exists(), "{extra:?} wrote a file");
    }
    let decal = r#"{"decals":[{"name":"l","image":"base.png","at":[0,0,0],"normal":[0,0,1],"up":[0,1,0],"size":[1,1]}]}"#;
    let done = run(&textured("gamedev_textures_decal", decal), &[]);
    assert!(String::from_utf8_lossy(&done.stderr).contains("decals"), "{done:?}");
    let unknown = r#"{"materials":{"stone":{"base":"base.png"}}}"#;
    let done = run(&textured("gamedev_textures_unknown", unknown), &[]);
    assert!(String::from_utf8_lossy(&done.stderr).contains("'stone'"), "{done:?}");
    let outside = r#"{"materials":{"wood":{"base":"../gamedev_textures_refused/base.png"}}}"#;
    let done = run(&textured("gamedev_textures_outside", outside), &[]);
    assert!(!done.status.success() && String::from_utf8_lossy(&done.stderr).contains("root"), "{done:?}");
}

#[test]
fn the_mcp_tool_takes_a_texture_set_too() {
    let dir = textured("gamedev_textures_mcp", WOOD);
    let request = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "gamedev_compile", "arguments": {
            "input": dir.join("crate.sculta"), "out": dir.join("m.glb"), "textures": dir.join("set.json")
        }}});
    let reply: Value = sculta_gamedev::mcp::handle_request(&request, &Files::within(std::slice::from_ref(&dir))).unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let glb = Glb::parse(&std::fs::read(dir.join("m.glb")).unwrap()).unwrap();
    assert_eq!(glb.json["images"].as_array().unwrap().len(), 2);
}

/// How much of the picture's width the upright faces `keep` picks show.
fn uv_width(mesh: &PolyMesh, keep: impl Fn(f64) -> bool) -> f32 {
    let sides = mesh.faces.iter().enumerate().filter(|(fi, f)| mesh.face_normal(*fi).z.abs() < 0.5 && keep(mesh.verts[f.verts[0]].x));
    let us = sides.map(|(_, f)| f).flat_map(|f| f.uvs.iter().map(|uv| uv[0]));
    let (lo, hi) = us.fold((f32::MAX, f32::MIN), |(lo, hi), u| (lo.min(u), hi.max(u)));
    hi - lo
}

#[test]
fn each_part_gets_its_own_picture_wrap() {
    let set = r#"{"materials":{"wood":{"base":"base.png","project":"cylinder","tile":1}}}"#;
    let dir = textured("gamedev_textures_cylinder", set);
    let pillar = "units(\"m\")\na = cylinder(0.5, 2, 24) | mat(\"wood\")";
    let width = |script: &str, keep: fn(f64) -> bool| {
        std::fs::write(dir.join("crate.sculta"), script).unwrap();
        let done = run(&dir, &["--pivot", "keep", "--collider", "none"]);
        assert!(done.status.success(), "{done:?}");
        uv_width(&read_glb_bytes(&std::fs::read(dir.join("out.glb")).unwrap()).unwrap(), keep)
    };
    let alone = width(pillar, |_| true);
    let pair = format!("{pillar} | move(-3, 0, 0)\nb = cylinder(0.5, 2, 24) | mat(\"wood\") | move(3, 0, 0)\ninst(b, at=[(6, 0, 0)], name=\"c\")");
    for keep in [(|x| x < 0.0) as fn(f64) -> bool, |x| (0.0..5.0).contains(&x), |x| x > 5.0] {
        assert!((width(&pair, keep) - alone).abs() < 0.05, "{} against {alone}", width(&pair, keep));
    }
}

fn split(script: &str, name: &str, set: bool) -> sculta_gamedev::Result<Vec<String>> {
    let dir = textured(name, WOOD);
    let mut template = options();
    if set {
        template.textures = Some(sculta_gamedev::Textures::load(&dir.join("set.json"), &Files::default())?);
    }
    let opts = SplitKitOptions { compile_template: template, jobs: 2, emit_tscn: false, emit_manifest: false, files: Files::default() };
    Ok(split_kit_scene(&scene(script), &dir.join("kit"), &opts)?.parts.into_iter().map(|p| p.part_name).collect())
}

#[test]
fn splitting_writes_a_part_seen_only_as_copies_once() {
    let script = "body = box(1, 1, 1)\n_screw = cylinder(0.1, 1, 12)\ninst(_screw, at=[(3, 0, 0), (4, 0, 0)])\ninst(body, at=[(9, 0, 0)], name=\"again\")";
    let names = split(script, "gamedev_split_copies", false).unwrap();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[0] == "body" && names[1].contains("screw"), "{names:?}");
    assert!(split("a = box(1, 1, 1) | mat(\"wood\")", "gamedev_split_textures", true).is_err());
}

#[test]
fn a_script_of_copies_alone_is_a_model() {
    assert_eq!(compiled("_a = box(1, 1, 1)\ninst(_a, at=[(0, 0, 0), (2, 0, 0)])").faces.len(), 24);
}

#[test]
fn a_picture_already_in_the_file_is_never_dropped() {
    let dir = textured("gamedev_textures_again", WOOD);
    assert!(run(&dir, &[]).status.success());
    let again = Command::new(env!("CARGO_BIN_EXE_sculta-gamedev"))
        .args(["compile", "out.glb", "--out", "again.glb"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&again.stderr);
    assert!(!again.status.success() && text.contains("'wood'"), "{text}");
}

#[test]
fn trim_strips_are_the_right_way_up() {
    let mut opts = options();
    opts.uv0_mode = sculta_gamedev::Uv0Mode::TrimSheet;
    let glb = compile_game_scene(&scene("a = box(4, 4, 1)"), &opts).unwrap().glb;
    let mesh = read_glb_bytes(&glb).unwrap();
    for (fi, face) in mesh.faces.iter().enumerate().filter(|(fi, _)| mesh.face_normal(*fi).z.abs() < 0.5) {
        for (a, &va) in face.verts.iter().enumerate() {
            for (b, &vb) in face.verts.iter().enumerate() {
                if mesh.verts[va].z > mesh.verts[vb].z + 0.1 {
                    assert!(face.uvs[a][1] > face.uvs[b][1], "face {fi} is upside down");
                }
            }
        }
    }
}

#[test]
fn a_batch_never_overwrites_its_input() {
    let dir = textured("gamedev_batch_same_folder", WOOD);
    assert!(run(&dir, &[]).status.success());
    let before = std::fs::read(dir.join("out.glb")).unwrap();
    let done = Command::new(env!("CARGO_BIN_EXE_sculta-gamedev"))
        .args(["batch", "out.glb", "crate.sculta", "--out-dir", "."])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&done.stderr).contains("one of the inputs"), "{done:?}");
    assert_eq!(std::fs::read(dir.join("out.glb")).unwrap(), before);
}

#[test]
fn a_3mf_file_keeps_its_unit() {
    let mut s = scene("units(\"mm\")\na = box(100, 100, 100)");
    let bytes = s.export_scene_bytes("3mf").unwrap();
    let mesh = sculta_gamedev::load_game_bytes(&bytes, "3mf", &Files::default()).unwrap().into_merged_mesh().unwrap();
    assert!((mesh.aabb().size().x - 0.1).abs() < 1e-6, "{:?}", mesh.aabb().size());
    s.unit = sculta_core::Unit::Meter;
}

#[test]
fn too_many_detail_levels_are_refused() {
    let mut opts = options();
    opts.lod_ratios = vec![0.5; 9];
    assert!(compile_game_scene(&scene("a = box(1, 1, 1)"), &opts).is_err());
}

#[test]
fn a_large_model_compiles_in_seconds() {
    let start = std::time::Instant::now();
    let mut opts = options();
    opts.collider = Some(sculta_gamedev::ColliderKind::ConvexHull);
    opts.generate_uv1 = true;
    let script = "_s = sphere(0.4)\ninst(_s, at=[(x, y, 0) for x in range(0, 16) for y in range(0, 16)])";
    let built = compile_game_scene(&scene(script), &opts).unwrap();
    assert!(built.report.lod0_triangles > 200_000);
    let uv1 = built.report.lightmap_uv1.unwrap();
    assert!(uv1.in_unit_bounds && uv1.overlapping_charts == 0 && uv1.chart_count > 1500, "{uv1:?}");
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}
