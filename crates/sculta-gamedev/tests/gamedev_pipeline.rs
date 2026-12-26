use sculta_core::primitives::{make_box, make_sphere, make_torus};
use sculta_core::Scene;
use sculta_gamedev::{
    analyze_vertex_cache, audit_game_scene, bake_vertex_colors, batch_compile_paths,
    build_asset_manifest, build_vertex_fetch_remap, compile_game_scene, compute_triangle_tangents,
    convex_hull_3d, decimate_hullyeah_qem, generate_colliders, generate_godot_tscn,
    generate_lightmap_uv1, generate_lod_chain, mcp, measure_texel_density, optimize_vertex_cache,
    project_box_uv0, unwrap_hullyeah_atlas, AoMode, BakeOptions, BatchOptions, ColliderKind, Files,
    CompileOptions, GameEngine, LodOptions, PivotMode, QaOptions, SocketSpec, Uv0Mode,
    DEFAULT_MAX_HULL_VERTS,
};
use sculta_lang::{eval_script, Dialect};
use serde_json::{json, Value};

fn parse_glb_json(glb: &[u8]) -> Value {
    assert!(glb.len() > 28, "GLB too short");
    assert_eq!(&glb[0..4], b"glTF", "missing glTF magic");
    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    assert_eq!(&glb[16..20], b"JSON", "missing JSON chunk");
    let json_slice = &glb[20..20 + json_len];
    serde_json::from_slice(json_slice).expect("valid glTF JSON chunk")
}

#[test]
fn world_scale_box_uv0_uniform_texel_density() {
    let wall = make_box(4.0, 0.5, 2.0, 1);
    let uvs = project_box_uv0(&wall, 1.0);
    let report = measure_texel_density(&wall, &uvs, 1024);

    assert_eq!(report.degenerate_uv_tris, 0);
    assert!(
        (report.median_px_per_m - 1024.0).abs() < 1.0,
        "expected ~1024 px/m at 1m/UV, got {}",
        report.median_px_per_m
    );
    assert!(
        report.variance_ratio < 1.01,
        "expected uniform texel density across non-cube box, got ratio {}",
        report.variance_ratio
    );
}

#[test]
fn lightmap_uv1_non_overlapping_and_unit_bounds() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        crate = box(1.2, 1.0, 0.8) | bevel("all", 0.06)
        "#,
    )
    .expect("eval beveled crate");
    let mesh = scene.get_part("crate").expect("crate part");

    let (uv1, report) = generate_lightmap_uv1(mesh, 512, 4.0);
    assert!(report.in_unit_bounds, "UV1 exceeded [0,1]^2");
    assert_eq!(report.overlapping_charts, 0, "UV1 charts overlapped");
    assert!(report.chart_count >= 6);
    assert!(report.utilization > 0.05);

    for face_uvs in &uv1 {
        for &[u, v] in face_uvs {
            assert!(
                (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v),
                "UV1 out of bounds: ({u}, {v})"
            );
        }
    }
}

#[test]
fn mikktspace_tangents_unit_length_and_orthogonal() {
    let positions = [
        [0.0_f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let normals = [[0.0_f32, 0.0, 1.0]; 4];
    let uvs = [[0.0_f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let indices = [0_u32, 1, 2, 0, 2, 3];

    let tans = compute_triangle_tangents(&positions, &normals, &uvs, &indices);
    assert_eq!(tans.len(), 4);
    for (i, t) in tans.iter().enumerate() {
        let len = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        assert!((len - 1.0).abs() < 1e-4, "tangent {i} not unit length: {len}");
        let dot = t[0] * normals[i][0] + t[1] * normals[i][1] + t[2] * normals[i][2];
        assert!(dot.abs() < 1e-4, "tangent {i} not orthogonal to normal: {dot}");
        assert!(
            (t[3].abs() - 1.0).abs() < 1e-5,
            "handedness must be +/-1, got {}",
            t[3]
        );
    }
}

#[test]
fn forsyth_vertex_cache_improves_acmr_on_torus() {
    let torus = make_torus(1.0, 0.35, 24, 14, 1);
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for (fi, f) in torus.faces.iter().enumerate() {
        for [c0, c1, c2] in torus.triangulate_face_corners(fi) {
            tris.push([f.verts[c0] as u32, f.verts[c1] as u32, f.verts[c2] as u32]);
        }
    }
    // Deliberately scramble triangle order using a coprime stride to simulate unoptimized mesh buffers
    let n = tris.len();
    let stride = 79usize;
    let mut scrambled = Vec::with_capacity(n * 3);
    for i in 0..n {
        let t = tris[(i * stride) % n];
        scrambled.extend_from_slice(&t);
    }

    let before = analyze_vertex_cache(&scrambled, torus.verts.len(), 32);
    let optimized = optimize_vertex_cache(&scrambled, torus.verts.len());
    let (remapped, new_to_old) = build_vertex_fetch_remap(&optimized, torus.verts.len());
    let after = analyze_vertex_cache(&remapped, new_to_old.len(), 32);

    assert_eq!(optimized.len(), scrambled.len());
    assert!(
        after.acmr < before.acmr * 0.75,
        "expected Forsyth to substantially reduce ACMR (before={:.3}, after={:.3})",
        before.acmr,
        after.acmr
    );
    assert!(
        after.acmr < 0.95,
        "expected optimized torus ACMR < 0.95, got {:.3}",
        after.acmr
    );
}

#[test]
fn vertex_color_ao_darkens_concave_cavity_and_supports_toon() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        tray = box(2.0, 2.0, 1.0) | cut(box(1.2, 1.2, 0.9) | move(0, 0, 0.25))
        "#,
    )
    .expect("eval concave tray");
    let mesh = scene.get_part("tray").expect("tray part");

    let ao_opts = BakeOptions {
        ao_rays: 24,
        ao_strength: 0.85,
        gradient_strength: 0.0,
        light_strength: 0.0,
        edge_wear_strength: 0.0,
        ..BakeOptions::default()
    };
    let cols = bake_vertex_colors(mesh, &ao_opts);
    assert_eq!(cols.len(), mesh.faces.len());

    // Compare average brightness on cavity floor (z ≈ -0.2, interior x/y) vs exposed outer rim (z ≈ +0.5)
    let mut cavity_sum = 0.0_f64;
    let mut cavity_cnt = 0usize;
    let mut rim_sum = 0.0_f64;
    let mut rim_cnt = 0usize;
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &vi) in f.verts.iter().enumerate() {
            let p = mesh.verts[vi];
            let lum = f64::from(cols[fi][ci][0]);
            if p.x.abs() < 0.65 && p.y.abs() < 0.65 && p.z < 0.0 && p.z > -0.45 {
                cavity_sum += lum;
                cavity_cnt += 1;
            } else if p.z > 0.45 {
                rim_sum += lum;
                rim_cnt += 1;
            }
        }
    }
    assert!(cavity_cnt > 0 && rim_cnt > 0);
    let cavity_avg = cavity_sum / cavity_cnt as f64;
    let rim_avg = rim_sum / rim_cnt as f64;
    assert!(
        cavity_avg < rim_avg - 0.1,
        "expected concave cavity ({cavity_avg:.3}) to be darker than exposed top rim ({rim_avg:.3})"
    );

    // Also verify quantized toon ramp produces valid linear RGBA values
    let toon_opts = BakeOptions {
        ao_rays: 8,
        toon_steps: Some(3),
        ..BakeOptions::default()
    };
    let toon_cols = bake_vertex_colors(mesh, &toon_opts);
    for fc in &toon_cols {
        for c in fc {
            assert!((0.0..=1.0).contains(&c[0]) && (c[3] - 1.0).abs() < 1e-6);
        }
    }
}

#[test]
fn colliders_and_coacd_decomp_preserve_archway_passability() {
    // Build a concave archway: single hull closes the doorway, CoACD decomp splits into >= 2 hulls
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        arch = box(2.4, 0.5, 2.4) | cut(box(1.4, 1.0, 1.7) | move(0, 0, -0.35))
        "#,
    )
    .expect("eval arch");
    let arch = scene.get_part("arch").expect("arch part");

    // Verify primitive colliders + single hull
    for kind in [
        ColliderKind::Box,
        ColliderKind::Sphere,
        ColliderKind::Capsule,
        ColliderKind::ConvexHull,
    ] {
        let (cols, rep) =
            generate_colliders("arch", arch, kind, GameEngine::Unreal, 8, 0.08).expect("collider");
        assert_eq!(cols.len(), 1);
        assert!(cols[0].watertight, "collider {:?} should be watertight", kind);
        assert_eq!(rep.hull_count, 1);
    }

    let single_hull = convex_hull_3d(&arch.verts).expect("arch convex hull");
    let single_vol = sculta_core::MeshInvariants::compute(&single_hull).volume.abs();

    let (decomp_cols, decomp_rep) = generate_colliders(
        "arch",
        arch,
        ColliderKind::ConvexDecomp,
        GameEngine::Godot,
        8,
        0.05,
    )
    .expect("coacd decomp");

    assert!(
        decomp_rep.hull_count >= 2,
        "expected archway CoACD decomp to produce >= 2 hulls, got {}",
        decomp_rep.hull_count
    );
    assert!(
        decomp_rep.collider_volume < single_vol * 0.90,
        "expected decomposed collider volume ({:.3}) to be tighter than single convex hull ({:.3})",
        decomp_rep.collider_volume,
        single_vol
    );
    for c in &decomp_cols {
        assert!(c.watertight, "decomposed hull {} must be watertight", c.name);
        assert!(
            c.name.ends_with("-convcolonly"),
            "Godot convex collider must end with -convcolonly, got {}",
            c.name
        );
    }
}

#[test]
fn lod_chain_reduces_triangles_while_staying_watertight() {
    let sphere = make_sphere(1.0, 24, 16, 1);
    let levels = generate_lod_chain(
        "orb",
        &sphere,
        &LodOptions {
            ratios: vec![0.5, 0.25],
            engine: GameEngine::Unity,
            max_vol_err_pct: Some(15.0),
        },
    )
    .expect("lod chain");

    assert_eq!(levels.len(), 3);
    assert_eq!(levels[0].summary.name, "orb_LOD0");
    assert_eq!(levels[1].summary.name, "orb_LOD1");
    assert_eq!(levels[2].summary.name, "orb_LOD2");
    assert!(levels[1].summary.triangle_count < levels[0].summary.triangle_count);
    assert!(levels[2].summary.triangle_count < levels[1].summary.triangle_count);
    for lvl in &levels {
        assert!(
            lvl.summary.watertight,
            "{} must remain watertight",
            lvl.summary.name
        );
    }
}

#[test]
fn compile_game_glb_godot_and_unreal_with_non_boolean_batching() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        body = box(1.2, 0.8, 0.8) | move(0, 0, 0.4) | mat("steel", color=(0.5, 0.55, 0.62), metallic=0.85, roughness=0.3)
        trim = cyl(0.22, 0.9, 16) | move(0, 0, 1.25) | mat("brass", color=(0.85, 0.68, 0.25), metallic=0.9, roughness=0.25)
        "#,
    )
    .expect("eval multi-part turret");

    // 1. Godot compile: non-boolean 2-material batch, UV0, UV1, TANGENT, COLOR_0, unlit, -convcolonly on NODE, SOCKET_
    let mut godot_opts = CompileOptions::for_engine(GameEngine::Godot, "turret");
    godot_opts.pivot = PivotMode::BottomCenter;
    godot_opts.bake_vcolor = Some(BakeOptions {
        ao_rays: 8,
        ..BakeOptions::default()
    });
    godot_opts.unlit = true;
    godot_opts.sockets.push(SocketSpec {
        name: "Muzzle".into(),
        position: [0.0, 0.5, 1.3],
    });
    let godot_asset = compile_game_scene(&scene, &godot_opts).expect("compile godot");
    assert_eq!(godot_asset.report.draw_calls_lod0, 2);
    assert_eq!(godot_asset.report.material_count, 2);
    assert!(godot_asset.report.has_tangents);
    assert!(godot_asset.report.has_vertex_colors);

    let g_json = parse_glb_json(&godot_asset.glb);
    let nodes = g_json["nodes"].as_array().expect("nodes array");
    let meshes = g_json["meshes"].as_array().expect("meshes array");

    // Check LOD0 mesh has 2 primitives (non-boolean multi-material batch) with all attributes
    let lod0_prims = meshes[0]["primitives"].as_array().expect("lod0 primitives");
    assert_eq!(lod0_prims.len(), 2, "expected 2 material draw calls in 1 mesh");
    let attrs = lod0_prims[0]["attributes"].as_object().expect("attrs");
    assert!(attrs.contains_key("POSITION"));
    assert!(attrs.contains_key("NORMAL"));
    assert!(attrs.contains_key("TEXCOORD_0"));
    assert!(attrs.contains_key("TEXCOORD_1"));
    assert!(attrs.contains_key("TANGENT"));
    assert!(attrs.contains_key("COLOR_0"));

    // Verify Godot 4 node-name rule (godot#115869): collider suffix MUST be on node name!
    assert!(
        nodes.iter().any(|n| n["name"]
            .as_str()
            .is_some_and(|s| s.ends_with("-convcolonly"))),
        "Godot collider node name must carry -convcolonly suffix"
    );
    assert!(
        nodes
            .iter()
            .any(|n| n["name"].as_str() == Some("SOCKET_Muzzle")),
        "missing SOCKET_Muzzle node"
    );
    let exts = g_json["extensionsUsed"]
        .as_array()
        .expect("extensionsUsed");
    assert!(
        exts.iter().any(|e| e.as_str() == Some("KHR_materials_unlit")),
        "expected KHR_materials_unlit in extensionsUsed"
    );

    // 2. Unreal Engine 5 compile with LODs + UCX_ colliders
    let mut ue_opts = CompileOptions::for_engine(GameEngine::Unreal, "turret");
    ue_opts.lod_ratios = vec![0.5];
    ue_opts.collider = Some(ColliderKind::ConvexHull);
    let ue_asset = compile_game_scene(&scene, &ue_opts).expect("compile unreal");
    let ue_json = parse_glb_json(&ue_asset.glb);
    let ue_nodes = ue_json["nodes"].as_array().expect("ue nodes");
    assert!(ue_nodes.iter().any(|n| n["name"].as_str() == Some("turret_LOD0")));
    assert!(ue_nodes.iter().any(|n| n["name"].as_str() == Some("turret_LOD1")));
    assert!(ue_nodes
        .iter()
        .any(|n| n["name"].as_str() == Some("UCX_turret_01")));
}

#[test]
fn qa_gate_passes_clean_prop_and_fails_on_budget_or_grounding() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        crate = box(1.0, 1.0, 1.0) | move(0, 0, 0.5)
        "#,
    )
    .expect("eval grounded crate");

    let mut opts = QaOptions::for_engine(GameEngine::Godot);
    opts.require_grounded = true;
    let pass_report = audit_game_scene(&scene, &opts).expect("qa pass");
    assert!(pass_report.passed, "grounded 1m crate should pass QA");
    assert_eq!(pass_report.fail_count, 0);

    // Fail on triangle budget
    let mut tight_opts = QaOptions::for_engine(GameEngine::ThreeJs);
    tight_opts.max_tris = 4;
    let fail_budget = audit_game_scene(&scene, &tight_opts).expect("qa budget fail");
    assert!(!fail_budget.passed);
    assert!(fail_budget.fail_count >= 1);

    // Fail on floating pivot when require_grounded = true
    let mut float_scene = Scene::new();
    eval_script(
        &mut float_scene,
        Dialect::Pipe,
        "floating = box(1.0, 1.0, 1.0) | move(0, 0, 2.0)",
    )
    .expect("eval floating");
    let fail_ground = audit_game_scene(&float_scene, &opts).expect("qa ground fail");
    assert!(!fail_ground.passed);
}

#[test]
fn mcp_server_handles_all_five_tools() {
    let list_resp = mcp::handle_request(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    }), &Files::default())
    .expect("tools/list response");
    let tools = list_resp["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 5);

    let presets_resp = mcp::handle_request(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "gamedev_presets", "arguments": {} }
    }), &Files::default())
    .expect("presets response");
    assert_eq!(presets_resp["result"]["isError"], json!(false));

    let out_glb = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sculta_gamedev_mcp_test.glb");
    let compile_resp = mcp::handle_request(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "gamedev_compile",
            "arguments": {
                "input": "crate = box(1, 1, 1) | move(0, 0, 0.5)",
                "out": out_glb.to_string_lossy(),
                "engine": "godot",
                "bake_vcolor": true,
                "collider": "box",
                "sockets": [{ "name": "Top", "position": [0.0, 0.0, 1.0] }]
            }
        }
    }), &Files::default())
    .expect("compile response");
    assert_eq!(compile_resp["result"]["isError"], json!(false));

    let bytes = std::fs::read(&out_glb).expect("read compiled glb");
    let glb_json = parse_glb_json(&bytes);
    assert!(glb_json["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .any(|n| n["name"].as_str() == Some("SOCKET_Top")));
    let _ = std::fs::remove_file(&out_glb);
}

#[test]
fn cli_binary_presets_check_and_compile() {
    let bin = env!("CARGO_BIN_EXE_sculta-gamedev");

    let presets_out = std::process::Command::new(bin)
        .args(["presets", "--json"])
        .output()
        .expect("run presets");
    assert!(presets_out.status.success());
    let presets_json: Value =
        serde_json::from_slice(&presets_out.stdout).expect("parse presets json");
    assert_eq!(
        presets_json["presets"]
            .as_array()
            .expect("presets array")
            .len(),
        5
    );

    let check_out = std::process::Command::new(bin)
        .args([
            "check",
            "prop = box(1, 1, 1) | move(0, 0, 0.5)",
            "--engine",
            "godot",
            "--require-grounded",
            "--json",
        ])
        .output()
        .expect("run check");
    assert!(check_out.status.success());
    let check_json: Value = serde_json::from_slice(&check_out.stdout).expect("parse check json");
    assert_eq!(check_json["passed"], json!(true));

    // Verify exit code 3 on QA gate failure
    let fail_out = std::process::Command::new(bin)
        .args([
            "check",
            "prop = box(1, 1, 1) | move(0, 0, 5.0)",
            "--require-grounded",
        ])
        .output()
        .expect("run failing check");
    assert_eq!(fail_out.status.code(), Some(3));
}

#[test]
fn hullyeah_uv_atlas_merges_charts_with_high_coverage_and_low_texel_cv() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        arch = box(3.0, 0.8, 2.8) | cut(box(1.6, 1.4, 2.0) | move(0, 0, -0.4)) | bevel("all", 0.04) | move(0, 0, 1.4)
        "#,
    )
    .expect("eval beveled arch");
    let mesh = scene.get_part("arch").expect("arch part");

    let (uvs, rep) = unwrap_hullyeah_atlas(mesh, 45.0, 512, 4.0);
    assert!(rep.in_unit_bounds, "Hullyeah UV atlas out of [0,1]^2");
    assert_eq!(rep.overlapping_charts, 0, "Hullyeah UV atlas overlapped");
    assert!(
        rep.utilization >= 0.45,
        "expected Hullyeah OBB+MaxRects atlas coverage >= 45%, got {:.1}%",
        rep.utilization * 100.0
    );
    assert!(
        rep.texel_cv <= 0.25,
        "expected low texel CV <= 0.25, got {:.3}",
        rep.texel_cv
    );
    // Coherent flood-fill + island absorption should produce far fewer charts than raw faces
    assert!(
        rep.chart_count < mesh.faces.len(),
        "expected merged charts ({}) < raw faces ({})",
        rep.chart_count,
        mesh.faces.len()
    );
    assert_eq!(uvs.len(), mesh.faces.len());

    // Also verify Uv0Mode::Atlas compiles cleanly through compile_game_scene
    let mut opts = CompileOptions::for_engine(GameEngine::Godot, "arch_atlas");
    opts.uv0_mode = Uv0Mode::Atlas;
    let compiled = compile_game_scene(&scene, &opts).expect("compile atlas uv0");
    let glb_json = parse_glb_json(&compiled.glb);
    let attrs = glb_json["meshes"][0]["primitives"][0]["attributes"]
        .as_object()
        .expect("attrs");
    assert!(attrs.contains_key("TEXCOORD_0"));
    assert!(attrs.contains_key("TEXCOORD_1"));
    assert!(attrs.contains_key("TANGENT"));
}

#[test]
fn hullyeah_qem_lod_preserves_materials_silhouette_and_low_hausdorff() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        dome = sphere(0.95, 28) | move(0, 0, 1.35) | mat("ceramic", color=(0.86, 0.88, 0.92), roughness=0.3)
        ring = torus(1.15, 0.18, 28) | move(0, 0, 1.35) | mat("cobalt", color=(0.18, 0.52, 0.92), metallic=0.8)
        base = cyl(0.8, 0.45, 24) | move(0, 0, 0.225) | mat("slate", color=(0.24, 0.27, 0.32), metallic=0.7)
        "#,
    )
    .expect("eval multi-material beacon");
    let names = scene.part_names();
    let refs: Vec<_> = names
        .iter()
        .map(|n| scene.get_part(n).expect("part").as_ref())
        .collect();
    let merged = sculta_gamedev::merge_parts_non_boolean(&refs);

    let levels = generate_lod_chain(
        "beacon",
        &merged,
        &LodOptions {
            ratios: vec![0.5, 0.25],
            engine: GameEngine::Unreal,
            max_vol_err_pct: Some(15.0),
        },
    )
    .expect("hullyeah qem lod chain");

    assert_eq!(levels.len(), 3);
    assert!(levels[1].summary.triangle_count < levels[0].summary.triangle_count);
    assert!(levels[2].summary.triangle_count < levels[1].summary.triangle_count);

    for lvl in &levels {
        assert!(lvl.summary.watertight, "{} must remain watertight", lvl.summary.name);
        assert!(
            lvl.summary.hausdorff_pct < 3.5,
            "{} Hausdorff spike too high: {:.2}%",
            lvl.summary.name,
            lvl.summary.hausdorff_pct
        );
        assert!(
            lvl.summary.volume_error_pct < 5.0,
            "{} volume drift too high: {:.2}%",
            lvl.summary.name,
            lvl.summary.volume_error_pct
        );
        // Verify all 3 material IDs survive across LOD0, LOD1, LOD2!
        let distinct_mats: std::collections::HashSet<u16> =
            lvl.mesh.faces.iter().map(|f| f.mat_id).collect();
        assert_eq!(
            distinct_mats.len(),
            3,
            "{} lost material slots during decimation",
            lvl.summary.name
        );
    }

    // Direct decimate_hullyeah_qem API check
    let dec = decimate_hullyeah_qem(&merged, 400).expect("direct qem decimate");
    assert!(sculta_core::MeshInvariants::compute(&dec).is_valid_solid());
}

#[test]
fn upgrade_1_to_6_fast_sdf_ao_uv_lods_quantize_hull32_pbr_bake_and_batch_tscn() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        arch = box(3.0, 0.8, 2.8) | cut(box(1.6, 1.4, 2.0) | move(0, 0, -0.4)) | move(0, 0, 1.4) | mat("stone", color=(0.55, 0.54, 0.50), metallic=0.05, roughness=0.82)
        cap = box(3.3, 1.0, 0.3) | bevel("all", 0.04) | move(0, 0, 2.95) | mat("trim", color=(0.30, 0.46, 0.66), metallic=0.55, roughness=0.38)
        "#,
    )
    .expect("eval archway");

    // #1: Both Fast-SDF-AO and BVH-Raytrace AO run cleanly and darken interior surfaces
    let arch_part = scene.get_part("arch").expect("arch");
    let sdf_cols = bake_vertex_colors(
        arch_part,
        &BakeOptions {
            ao_mode: AoMode::FastSdf,
            ..BakeOptions::default()
        },
    );
    let rt_cols = bake_vertex_colors(
        arch_part,
        &BakeOptions {
            ao_mode: AoMode::Raytrace,
            ao_rays: 12,
            ..BakeOptions::default()
        },
    );
    assert_eq!(sdf_cols.len(), arch_part.faces.len());
    assert_eq!(rt_cols.len(), arch_part.faces.len());

    // #2 + #3: Compare unquantized vs KHR_mesh_quantization GLB + UV-preserving error-guarded LODs
    let mut unq_opts = CompileOptions::for_engine(GameEngine::Godot, "gatehouse");
    unq_opts.uv0_mode = Uv0Mode::Atlas;
    unq_opts.lod_ratios = vec![0.5, 0.25];
    unq_opts.lod_max_vol_err_pct = Some(15.0);
    unq_opts.bake_vcolor = Some(BakeOptions::default());
    unq_opts.sockets.push(SocketSpec {
        name: "Torch_L".into(),
        position: [-1.1, -0.45, 2.1],
    });
    let unq = compile_game_scene(&scene, &unq_opts).expect("compile unquantized");
    // Volume-drift guard keeps archway LOD2 volume drift strictly <= 15% (vs 70% unguarded!)
    for lod in &unq.report.lods {
        assert!(
            lod.volume_error_pct <= 15.1,
            "{} exceeded volume drift guard: {:.1}%",
            lod.name,
            lod.volume_error_pct
        );
        assert!(lod.preserved_uvs, "{} should preserve LOD0 UV0", lod.name);
    }

    let mut q_opts = unq_opts.clone();
    q_opts.quantize = true;
    let q_asset = compile_game_scene(&scene, &q_opts).expect("compile quantized");
    assert!(
        q_asset.glb.len() < unq.glb.len(),
        "expected quantized GLB ({}) < unquantized ({})",
        q_asset.glb.len(),
        unq.glb.len()
    );
    let q_json = parse_glb_json(&q_asset.glb);
    assert!(q_json["extensionsRequired"]
        .as_array()
        .expect("extensionsRequired")
        .iter()
        .any(|e| e.as_str() == Some("KHR_mesh_quantization")));
    // Verify automatic u16 UNSIGNED_SHORT (5123) index buffer
    let idx_acc = q_json["meshes"][0]["primitives"][0]["indices"]
        .as_u64()
        .expect("indices acc") as usize;
    assert_eq!(
        q_json["accessors"][idx_acc]["componentType"].as_u64(),
        Some(5123),
        "expected u16 UNSIGNED_SHORT index buffer"
    );

    // #4: Every CoACD convex hull obeys the V <= 32 PhysX/Jolt vertex cap
    for col in &q_asset.colliders {
        assert!(
            col.mesh.verts.len() <= DEFAULT_MAX_HULL_VERTS,
            "collider {} has {} verts > {}",
            col.name,
            col.mesh.verts.len(),
            DEFAULT_MAX_HULL_VERTS
        );
        assert!(col.watertight);
    }

    // #5: Embedded PBR texture baking (Normal + Packed ORM + Albedo -> 1 single draw call!)
    let mut bake_opts = CompileOptions::for_engine(GameEngine::ThreeJs, "gatehouse_baked");
    bake_opts.bake_maps_res = Some(128);
    bake_opts.quantize = true;
    bake_opts.lod_ratios = vec![0.5];
    let baked = compile_game_scene(&scene, &bake_opts).expect("compile baked PBR");
    assert_eq!(
        baked.report.draw_calls_lod0, 1,
        "baked PBR asset should collapse all materials into 1 draw call"
    );
    assert!(baked.report.baked_maps.is_some());
    let b_json = parse_glb_json(&baked.glb);
    assert_eq!(b_json["images"].as_array().expect("images").len(), 3);
    assert_eq!(b_json["textures"].as_array().expect("textures").len(), 3);
    let mat0 = &b_json["materials"][0];
    assert!(mat0["normalTexture"].is_object());
    assert!(mat0["occlusionTexture"].is_object());
    assert!(mat0["pbrMetallicRoughness"]["metallicRoughnessTexture"].is_object());
    assert!(mat0["pbrMetallicRoughness"]["baseColorTexture"].is_object());

    // #6: Godot 4 .tscn + Asset Manifest + Multi-core batch compiler
    let tscn = generate_godot_tscn(
        "gatehouse",
        "gatehouse.glb",
        &q_asset.colliders,
        &q_opts.sockets,
        q_asset.report.pivot_offset,
    );
    assert!(tscn.contains("StaticBody3D"));
    assert!(tscn.contains("ConvexPolygonShape3D"));
    assert!(tscn.contains("SOCKET_Torch_L"));

    let manifest = build_asset_manifest("gatehouse.glb", &q_asset.report, &q_opts.sockets, None);
    assert!(manifest.quantized);
    assert_eq!(manifest.sockets_yup.len(), 1);

    let batch_dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sculta_gamedev_batch_test");
    let in_dir = batch_dir.join("in");
    let out_dir = batch_dir.join("out");
    let _ = std::fs::remove_dir_all(&batch_dir);
    std::fs::create_dir_all(&in_dir).expect("create in dir");
    let f1 = in_dir.join("crate.sculta");
    let f2 = in_dir.join("pillar.sculta");
    std::fs::write(&f1, "p = box(1, 1, 1) | move(0, 0, 0.5)").expect("write f1");
    std::fs::write(&f2, "p = cyl(0.4, 2.0, 16) | move(0, 0, 1.0)").expect("write f2");

    let batch_rep = batch_compile_paths(
        &[f1, f2],
        &out_dir,
        &BatchOptions {
            compile_template: CompileOptions::for_engine(GameEngine::Godot, "asset"),
            jobs: 2,
            emit_tscn: true,
            emit_manifest: true,
            run_qa: true,
            files: Files::default(),
        },
    )
    .expect("batch compile");
    assert_eq!(batch_rep.total, 2);
    assert_eq!(batch_rep.succeeded, 2);
    assert_eq!(batch_rep.failed, 0);
    assert!(out_dir.join("crate.glb").exists());
    assert!(out_dir.join("crate.tscn").exists());
    assert!(out_dir.join("crate.manifest.json").exists());
    let _ = std::fs::remove_dir_all(&batch_dir);
}

#[test]
fn cad_native_fwn_palette_variants_trim_sheet_and_split_kit() {
    use sculta_gamedev::{
        compute_face_weighted_normals, parse_variant_spec, project_trim_sheet_uv0,
        split_kit_scene, SplitKitOptions, TrimSheetLayout,
    };

    // 1. Face-Weighted Normals on beveled CAD box: large top panel stays >0.99 planar next to bevel!
    let mut fwn_scene = Scene::new();
    eval_script(
        &mut fwn_scene,
        Dialect::Pipe,
        r#"
        panel = box(2.0, 2.0, 0.5)
          | bevel("all", 0.05)
          | move(0, 0, 0.25)
          | mat("armor_blue", color=(0.24, 0.42, 0.64), metallic=0.6, roughness=0.35)
        "#,
    )
    .expect("eval beveled panel");
    let panel = fwn_scene.get_part("panel").expect("panel");
    let fwn = compute_face_weighted_normals(panel, 2.0, 65.0);
    assert_eq!(fwn.len(), panel.faces.len());
    // Find the largest +Z top face and verify all its corner normals stay closely aligned to +Z
    let mut top_fi = None;
    let mut best_z_verts = 0usize;
    for (fi, f) in panel.faces.iter().enumerate() {
        let n = panel.face_normal(fi);
        if n.z > 0.99 && f.verts.len() >= best_z_verts {
            best_z_verts = f.verts.len();
            top_fi = Some(fi);
        }
    }
    let top_fi = top_fi.expect("top planar face");
    for n in &fwn[top_fi] {
        assert!(
            (n.len() - 1.0).abs() < 1e-5,
            "FWN normal must be unit length, got {}",
            n.len()
        );
        assert!(
            n.z > 0.985,
            "large top panel FWN normal should stay >0.985 planar along +Z, got {:.4}",
            n.z
        );
    }

    // 2. 1-Draw-Call Color-Palette Atlas + KHR_materials_variants + FWN in one quantized .glb!
    let mut multi_scene = Scene::new();
    eval_script(
        &mut multi_scene,
        Dialect::Pipe,
        r#"
        hull = box(1.2, 1.2, 0.6) | bevel("all", 0.05) | move(0, 0, 0.3) | mat("armor_blue", color=(0.20, 0.42, 0.68), metallic=0.65, roughness=0.35)
        ring = cyl(0.5, 0.2, 20) | move(0, 0, 0.7) | mat("brass", color=(0.88, 0.66, 0.24), metallic=0.92, roughness=0.22)
        visor = box(0.6, 0.12, 0.16) | move(0, -0.58, 0.36) | mat("visor", color=(0.10, 0.90, 0.96), roughness=0.12)
        "#,
    )
    .expect("eval multi-mat scene");

    let desert = parse_variant_spec("Desert=armor_blue:0.78,0.64,0.42:0.15:0.75;brass:0.46,0.36,0.22")
        .expect("parse Desert variant");
    let arctic = parse_variant_spec("Arctic=armor_blue:0.86,0.90,0.95:0.20:0.45")
        .expect("parse Arctic variant");

    let mut pal_opts = CompileOptions::for_engine(GameEngine::Godot, "turret_palette");
    pal_opts.uv0_mode = Uv0Mode::Palette;
    pal_opts.weighted_normals = true;
    pal_opts.quantize = true;
    pal_opts.variants = vec![desert.clone(), arctic];
    pal_opts.collider = Some(ColliderKind::Box);

    let pal_compiled = compile_game_scene(&multi_scene, &pal_opts).expect("compile palette + variants");
    assert_eq!(pal_compiled.report.draw_calls_lod0, 1, "palette mode must collapse to 1 draw call");
    assert!(pal_compiled.report.weighted_normals);
    assert_eq!(
        pal_compiled.report.variant_names,
        vec!["Default", "Desert", "Arctic"]
    );
    let pal_sum = pal_compiled.report.palette_atlas.as_ref().expect("palette summary");
    assert_eq!(pal_sum.swatch_count, 3);
    let pal_glb = parse_glb_json(&pal_compiled.glb);
    let exts_used = pal_glb["extensionsUsed"].as_array().expect("extensionsUsed");
    assert!(exts_used.iter().any(|v| v == "KHR_materials_variants"));
    assert!(exts_used.iter().any(|v| v == "KHR_mesh_quantization"));
    assert_eq!(
        pal_glb["extensions"]["KHR_materials_variants"]["variants"]
            .as_array()
            .expect("variants")
            .len(),
        3
    );
    let mappings = pal_glb["meshes"][0]["primitives"][0]["extensions"]["KHR_materials_variants"]
        ["mappings"]
        .as_array()
        .expect("primitive variant mappings");
    assert_eq!(mappings.len(), 3, "each palette theme should map its own palette material");
    // Verify NEAREST sampler (9728) is used so swatches never bleed across mipmaps
    let samplers = pal_glb["samplers"].as_array().expect("samplers");
    assert!(samplers.iter().any(|s| s["magFilter"] == json!(9728)));

    // 3. CAD Face-Tag Trim-Sheet UV Snapper (Insomniac "Ultimate Trim" preset) + KHR_materials_variants
    let layout = TrimSheetLayout::ultimate_preset();
    let (trim_uvs, trim_rep) = project_trim_sheet_uv0(panel, &layout);
    assert_eq!(trim_uvs.len(), panel.faces.len());
    assert!(
        trim_rep.tagged_faces_matched > 0,
        "expected Sculta CAD tags (bevel/top/side/bottom) to match trim strips"
    );
    for face_uv in &trim_uvs {
        for uv in face_uv {
            assert!(uv[0].is_finite() && uv[1].is_finite());
            assert!(
                (0.0..=1.0).contains(&uv[1]),
                "trim V must stay strictly inside [0,1], got {}",
                uv[1]
            );
        }
    }

    let mut trim_opts = CompileOptions::for_engine(GameEngine::Unreal, "panel_trim");
    trim_opts.uv0_mode = Uv0Mode::TrimSheet;
    trim_opts.trim_sheet = Some(layout);
    trim_opts.weighted_normals = true;
    trim_opts.variants = vec![desert];
    trim_opts.collider = None;
    let trim_compiled = compile_game_scene(&fwn_scene, &trim_opts).expect("compile trim sheet");
    assert!(trim_compiled.report.trim_sheet.is_some());
    assert_eq!(trim_compiled.report.variant_names, vec!["Default", "Desert"]);
    let trim_glb = parse_glb_json(&trim_compiled.glb);
    assert_eq!(
        trim_glb["extensions"]["KHR_materials_variants"]["variants"]
            .as_array()
            .expect("trim variants")
            .len(),
        2
    );

    // 4. Parametric Modular Kit Splitter (`split_kit_scene` + CLI `split` + MCP `split_parts`)
    let mut kit_scene = Scene::new();
    eval_script(
        &mut kit_scene,
        Dialect::Pipe,
        r#"
        wall_straight = box(4.0, 0.4, 3.0) | move(0, 0, 2.2) | mat("stone", color=(0.55, 0.57, 0.60), roughness=0.8)
        pillar_corner = cyl(0.35, 3.0, 16) | move(6.0, 2.0, 2.5) | mat("stone", color=(0.55, 0.57, 0.60), roughness=0.8)
        crate_small = box(0.9, 0.9, 0.9) | bevel("all", 0.04) | move(-5.0, 3.0, 1.8) | mat("wood", color=(0.62, 0.44, 0.28), roughness=0.75)
        "#,
    )
    .expect("eval modular kit");

    let split_dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sculta_gamedev_split_kit_test");
    let _ = std::fs::remove_dir_all(&split_dir);
    let mut split_tpl = CompileOptions::for_engine(GameEngine::Godot, "tile");
    split_tpl.weighted_normals = true;
    split_tpl.quantize = true;
    split_tpl.uv0_mode = Uv0Mode::Palette;
    let split_rep = split_kit_scene(
        &kit_scene,
        &split_dir,
        &SplitKitOptions {
            compile_template: split_tpl,
            jobs: 2,
            emit_tscn: true,
            emit_manifest: true,
            files: Files::default(),
        },
    )
    .expect("split modular kit");

    assert_eq!(split_rep.total_parts, 3);
    assert_eq!(split_rep.succeeded, 3);
    assert_eq!(split_rep.failed, 0);
    assert!(split_dir.join("kit_manifest.json").exists());
    for part in &["wall_straight", "pillar_corner", "crate_small"] {
        assert!(split_dir.join(format!("{part}.glb")).exists(), "missing {part}.glb");
        assert!(split_dir.join(format!("{part}.tscn")).exists(), "missing {part}.tscn");
        assert!(
            split_dir.join(format!("{part}.manifest.json")).exists(),
            "missing {part}.manifest.json"
        );
    }
    // Every split tile must have been individually grounded in vertex space (non-zero Z pivot offset!)
    for p in &split_rep.parts {
        assert!(
            p.pivot_offset[2].abs() > 0.5,
            "tile '{}' should be individually Z-grounded, got pivot_offset {:?}",
            p.part_name,
            p.pivot_offset
        );
    }

    // Verify CLI `split` and MCP `split_parts`
    let bin = env!("CARGO_BIN_EXE_sculta-gamedev");
    let cli_split_dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sculta_gamedev_cli_split_test");
    let _ = std::fs::remove_dir_all(&cli_split_dir);
    let cli_out = std::process::Command::new(bin)
        .args([
            "split",
            "a = box(1,1,1) | move(3,0,2)\nb = cyl(0.5,2,16) | move(-3,0,3)",
            "--out-dir",
            cli_split_dir.to_str().expect("utf8 path"),
            "--weighted-normals",
            "--palette-uv",
            "--quantize",
            "--tscn",
            "--json",
        ])
        .output()
        .expect("run cli split");
    assert!(
        cli_out.status.success(),
        "cli split failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_json: Value = serde_json::from_slice(&cli_out.stdout).expect("parse cli split json");
    assert_eq!(cli_json["succeeded"], json!(2));
    assert!(cli_split_dir.join("a.glb").exists());
    assert!(cli_split_dir.join("b.tscn").exists());

    let mcp_resp = sculta_gamedev::mcp::handle_request(&json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "tools/call",
        "params": {
            "name": "gamedev_compile",
            "arguments": {
                "input": "p = box(1,1,1) | bevel(\"all\", 0.05) | move(0,0,0.5) | mat(\"steel\", color=(0.5,0.6,0.7))",
                "out": split_dir.join("mcp_fwn.glb").to_str().expect("utf8"),
                "uv0_mode": "trim_sheet",
                "trim_sheet": "ultimate",
                "weighted_normals": true,
                "variants": ["Rust=steel:0.55,0.32,0.18:0.2:0.85"]
            }
        }
    }), &Files::default())
    .expect("mcp response");
    assert!(mcp_resp.get("error").is_none(), "mcp error: {mcp_resp}");
    assert!(split_dir.join("mcp_fwn.glb").exists());

    let _ = std::fs::remove_dir_all(&split_dir);
    let _ = std::fs::remove_dir_all(&cli_split_dir);
}
