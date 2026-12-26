//! `sculta-gamedev` CLI & opt-in stdio MCP server (`sculta-gamedev --mcp`).
//!
//! Exit codes:
//! - `0`: success
//! - `1`: runtime / geometry / I/O error
//! - `2`: invalid CLI usage
//! - `3`: QA gate failed (`sculta-gamedev check`)

use sculta_gamedev::{
    audit_game_mesh, audit_game_scene, batch_compile_paths, build_asset_manifest,
    compile_game_mesh, compile_game_scene, generate_colliders_capped, generate_godot_tscn,
    generate_lod_chain, load_game_path_or_inline, mcp, parse_variant_spec, split_kit_scene, AoMode,
    BakeOptions, BatchOptions, ColliderKind, CompileOptions, Files, GameEngine, LoadedGameInput,
    LodOptions, MaterialVariant, PivotMode, QaOptions, QaStatus, SocketSpec, SplitKitOptions,
    Textures, TrimSheetLayout, Uv0Mode, DEFAULT_FWN_POWER, DEFAULT_MAX_HULL_VERTS,
};
use sculta_core::fs_roots;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

fn print_help() {
    eprintln!(
        "sculta-gamedev {} — Opt-in game-asset compiler & QA gate for Sculta\n\
         \n\
         USAGE:\n\
         \x20 sculta-gamedev presets [--json]\n\
         \x20 sculta-gamedev check <input> [--engine godot|unity|unreal|threejs|bevy]\n\
         \x20                       [--max-tris N] [--max-draw-calls N] [--require-grounded] [--json]\n\
         \x20 sculta-gamedev compile <input> --out <file.glb> [OPTIONS]\n\
         \x20   --engine godot|unity|unreal|threejs|bevy   Target engine preset (default: godot)\n\
         \x20   --name <asset_name>                        Root name for LODs/colliders\n\
         \x20   --pivot keep|bottom_center|center|bottom_corner\n\
         \x20   --uv0-mode box|atlas|palette|trim_sheet    UV0 strategy (world box, Hullyeah atlas, 1-draw palette, or trim sheet)\n\
         \x20   --palette-uv                               Shortcut for --uv0-mode palette (64x64 Albedo+ORM swatch -> 1 draw call)\n\
         \x20   --trim-sheet <ultimate|layout.json>        Snap faces by CAD tags (bevel/top/side) onto horizontal trim strips\n\
         \x20   --weighted-normals                         Exact pre-triangulation Face-Weighted Normals on CAD n-gons\n\
         \x20   --weighted-normal-power <p>                FWN area exponent (default: 2.0)\n\
         \x20   --variant <Name=mat:r,g,b[:m[:r]];...>     Add KHR_materials_variants finish/theme (repeatable)\n\
         \x20   --textures <set.json>                      Pictures by material name, as sculta-texture takes them\n\
         \x20   --box-uv <meters>                          World-scale UV0 meters per tile (default: 1.0)\n\
         \x20   --uv1 / --no-uv1                           Generate lightmap TEXCOORD_1\n\
         \x20   --uv1-res <px>                             Lightmap resolution for gutter padding (default: 512)\n\
         \x20   --no-tangents                              Skip MikkTSpace TANGENT generation\n\
         \x20   --bake-ao                                  Bake Fast-SDF-AO (or BVH raytraced AO) into COLOR_0\n\
         \x20   --ao-mode fast_sdf|raytrace                AO solver (default: fast_sdf)\n\
         \x20   --ao-rays <N>                              Fibonacci AO rays when --ao-mode raytrace (default: 16)\n\
         \x20   --toon <steps>                             Quantize directional COLOR_0 ramp into N cel bands\n\
         \x20   --bake-maps <res>                          Bake embedded Normal+ORM+Albedo PNGs (1 draw call!)\n\
         \x20   --quantize                                 Enable KHR_mesh_quantization (~2x smaller GLB)\n\
         \x20   --unlit                                    Emit KHR_materials_unlit on materials\n\
         \x20   --no-vcache                                Disable Forsyth vertex cache optimization\n\
         \x20   --lods <0.5,0.25>                          Comma-separated LOD reduction ratios\n\
         \x20   --collider none|box|sphere|capsule|convex_hull|convex_decomp\n\
         \x20   --max-hulls <N>                            Max convex hulls for convex_decomp (default: 8)\n\
         \x20   --max-hull-verts <N>                       Max vertices per convex hull (default: 32)\n\
         \x20   --socket <Name=x,y,z>                      Add SOCKET_<Name> attachment node (repeatable)\n\
         \x20   --tscn <file.tscn>                         Emit Godot 4 .tscn sidecar (StaticBody3D + Marker3D)\n\
         \x20   --manifest <file.json>                     Emit cross-engine Asset Manifest JSON sidecar\n\
         \x20   --json                                     Emit machine-readable JSON report\n\
         \x20 sculta-gamedev split <kit.sculta> --out-dir <dir> [--engine ...] [--weighted-normals]\n\
         \x20                       [--palette-uv] [--trim-sheet ...] [--quantize] [--tscn] [--manifest] [--jobs N] [--json]\n\
         \x20 sculta-gamedev batch <inputs...> --out-dir <dir> [--jobs N] [--engine ...] [--quantize]\n\
         \x20                       [--bake-maps N] [--tscn] [--manifest] [--qa] [--json]\n\
         \x20 sculta-gamedev lods <input> [--engine ...] [--ratios 0.5,0.25] [--out <file.glb>] [--json]\n\
         \x20 sculta-gamedev collider <input> [--engine ...] [--kind decomp|hull|box|sphere|capsule]\n\
         \x20                          [--max-hulls N] [--out <file.glb>] [--json]\n\
         \x20 sculta-gamedev --mcp                        Run stdio JSON-RPC 2.0 MCP server\n\
         \n\
         \x20 --root <dir>  Read and write only inside this folder (any command, repeatable;\n\
         \x20               also SCULTA_MCP_ROOT)\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_ratios_csv(raw: &str) -> Result<Vec<f64>, String> {
    let mut out = Vec::new();
    for tok in raw.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let v: f64 = t
            .parse()
            .map_err(|_| format!("invalid LOD ratio '{t}'"))?;
        out.push(v);
    }
    Ok(out)
}

fn next_arg<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    *i += 1;
    args.get(*i)
        .map(String::as_str)
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn run_presets(args: &[String]) -> ExitCode {
    let json_mode = args.iter().any(|a| a == "--json");
    let presets: Vec<_> = GameEngine::ALL.iter().map(|e| e.preset()).collect();
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "presets": presets })).unwrap_or_default()
        );
    } else {
        for p in presets {
            println!(
                "{:<8} | {:<36} | tris<={:<6} | draws<={} | {}",
                p.engine.as_str(),
                p.label,
                p.default_tri_budget,
                p.default_max_draw_calls,
                p.collider_note
            );
        }
    }
    ExitCode::SUCCESS
}

fn run_check(args: &[String], files: &Files) -> ExitCode {
    if args.is_empty() {
        eprintln!("error: `check` requires <input>");
        return ExitCode::from(2);
    }
    let input = &args[0];
    let mut engine = GameEngine::Godot;
    let mut max_tris: Option<usize> = None;
    let mut max_draw_calls: Option<usize> = None;
    let mut require_grounded = false;
    let mut json_mode = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--engine" => match next_arg(args, &mut i, "--engine")
                .and_then(|s| GameEngine::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(e) => engine = e,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--max-tris" => match next_arg(args, &mut i, "--max-tris")
                .and_then(|s| s.parse::<usize>().map_err(|_| format!("invalid --max-tris '{s}'")))
            {
                Ok(v) => max_tris = Some(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--max-draw-calls" => match next_arg(args, &mut i, "--max-draw-calls").and_then(|s| {
                s.parse::<usize>()
                    .map_err(|_| format!("invalid --max-draw-calls '{s}'"))
            }) {
                Ok(v) => max_draw_calls = Some(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--require-grounded" => require_grounded = true,
            "--json" => json_mode = true,
            other => {
                eprintln!("error: unknown option '{other}' for `check`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let mut opts = QaOptions::for_engine(engine);
    if let Some(v) = max_tris {
        opts.max_tris = v;
    }
    if let Some(v) = max_draw_calls {
        opts.max_draw_calls = v;
    }
    opts.require_grounded = require_grounded;

    let (loaded, _) = match load_game_path_or_inline(input, files) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let report = match loaded {
        LoadedGameInput::Mesh(m) => audit_game_mesh(&m, &opts),
        LoadedGameInput::Scene(s) => audit_game_scene(&s, &opts),
    };
    let report = match report {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        println!(
            "QA [{}] {} (fails={}, warns={}, tris={}, draws={}, acmr={:.2}->{:.2})",
            report.engine.as_str(),
            if report.passed { "PASS" } else { "FAIL" },
            report.fail_count,
            report.warn_count,
            report.stats.triangles,
            report.stats.draw_calls,
            report.stats.acmr_raw,
            report.stats.acmr_optimized
        );
        for c in &report.checks {
            let tag = match c.status {
                QaStatus::Pass => "PASS",
                QaStatus::Warn => "WARN",
                QaStatus::Fail => "FAIL",
            };
            println!("  [{tag}] {:<20} {}", c.id, c.summary);
            if let Some(hint) = &c.hint {
                println!("         hint: {hint}");
            }
        }
    }

    if report.passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

fn run_compile(args: &[String], files: &Files) -> ExitCode {
    if args.is_empty() {
        eprintln!("error: `compile` requires <input>");
        return ExitCode::from(2);
    }
    let input = &args[0];
    let mut out_path: Option<String> = None;
    let mut engine = GameEngine::Godot;
    let mut custom_name: Option<String> = None;
    let mut pivot: Option<PivotMode> = None;
    let mut uv0_mode = Uv0Mode::Box;
    let mut box_uv: Option<f64> = None;
    let mut uv1_override: Option<bool> = None;
    let mut uv1_res: Option<u32> = None;
    let mut no_tangents = false;
    let mut bake_ao = false;
    let mut ao_mode = AoMode::FastSdf;
    let mut ao_rays: usize = 16;
    let mut toon_steps: Option<u8> = None;
    let mut bake_maps_res: Option<u32> = None;
    let mut quantize = false;
    let mut unlit = false;
    let mut weighted_normals = false;
    let mut weighted_normal_power = DEFAULT_FWN_POWER;
    let mut trim_sheet: Option<TrimSheetLayout> = None;
    let mut variants: Vec<MaterialVariant> = Vec::new();
    let mut textures: Option<String> = None;
    let mut no_vcache = false;
    let mut lods: Vec<f64> = Vec::new();
    let mut collider_override: Option<Option<ColliderKind>> = None;
    let mut max_hulls: usize = 8;
    let mut max_hull_verts: usize = DEFAULT_MAX_HULL_VERTS;
    let mut sockets: Vec<SocketSpec> = Vec::new();
    let mut tscn_out: Option<String> = None;
    let mut manifest_out: Option<String> = None;
    let mut json_mode = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => match next_arg(args, &mut i, "--out") {
                Ok(v) => out_path = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--engine" => match next_arg(args, &mut i, "--engine")
                .and_then(|s| GameEngine::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(e) => engine = e,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--name" => match next_arg(args, &mut i, "--name") {
                Ok(v) => custom_name = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--pivot" => match next_arg(args, &mut i, "--pivot")
                .and_then(|s| PivotMode::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(p) => pivot = Some(p),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--uv0-mode" => match next_arg(args, &mut i, "--uv0-mode")
                .and_then(|s| Uv0Mode::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(m) => uv0_mode = m,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--palette-uv" => uv0_mode = Uv0Mode::Palette,
            "--trim-sheet" => match next_arg(args, &mut i, "--trim-sheet") {
                Ok(spec) => match load_trim_sheet_arg(spec, files) {
                    Ok(layout) => {
                        uv0_mode = Uv0Mode::TrimSheet;
                        trim_sheet = Some(layout);
                    }
                    Err(msg) => {
                        eprintln!("error: {msg}");
                        return ExitCode::from(2);
                    }
                },
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--weighted-normals" => weighted_normals = true,
            "--weighted-normal-power" => {
                match next_arg(args, &mut i, "--weighted-normal-power").and_then(|s| {
                    s.parse::<f64>()
                        .map_err(|_| format!("invalid --weighted-normal-power '{s}'"))
                }) {
                    Ok(v) => {
                        weighted_normals = true;
                        weighted_normal_power = v;
                    }
                    Err(msg) => {
                        eprintln!("error: {msg}");
                        return ExitCode::from(2);
                    }
                }
            }
            "--variant" => match next_arg(args, &mut i, "--variant")
                .and_then(|s| parse_variant_spec(s).map_err(|e| e.to_string()))
            {
                Ok(v) => variants.push(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--textures" => match next_arg(args, &mut i, "--textures") {
                Ok(v) => textures = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--box-uv" => match next_arg(args, &mut i, "--box-uv")
                .and_then(|s| s.parse::<f64>().map_err(|_| format!("invalid --box-uv '{s}'")))
            {
                Ok(v) => box_uv = Some(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--uv1" => uv1_override = Some(true),
            "--no-uv1" => uv1_override = Some(false),
            "--uv1-res" => match next_arg(args, &mut i, "--uv1-res")
                .and_then(|s| s.parse::<u32>().map_err(|_| format!("invalid --uv1-res '{s}'")))
            {
                Ok(v) => uv1_res = Some(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--no-tangents" => no_tangents = true,
            "--bake-ao" => bake_ao = true,
            "--ao-mode" => match next_arg(args, &mut i, "--ao-mode")
                .and_then(|s| AoMode::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(m) => {
                    bake_ao = true;
                    ao_mode = m;
                }
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--ao-rays" => match next_arg(args, &mut i, "--ao-rays")
                .and_then(|s| s.parse::<usize>().map_err(|_| format!("invalid --ao-rays '{s}'")))
            {
                Ok(v) => {
                    bake_ao = true;
                    ao_rays = v;
                }
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--toon" => match next_arg(args, &mut i, "--toon")
                .and_then(|s| s.parse::<u8>().map_err(|_| format!("invalid --toon '{s}'")))
            {
                Ok(v) => {
                    bake_ao = true;
                    toon_steps = Some(v.max(2));
                }
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--bake-maps" => match next_arg(args, &mut i, "--bake-maps")
                .and_then(|s| s.parse::<u32>().map_err(|_| format!("invalid --bake-maps '{s}'")))
            {
                Ok(v) => bake_maps_res = Some(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--quantize" => quantize = true,
            "--unlit" => unlit = true,
            "--no-vcache" => no_vcache = true,
            "--lods" => match next_arg(args, &mut i, "--lods").and_then(parse_ratios_csv) {
                Ok(v) => lods = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--collider" => match next_arg(args, &mut i, "--collider") {
                Ok(s) if s.eq_ignore_ascii_case("none") => collider_override = Some(None),
                Ok(s) => match ColliderKind::from_str(s) {
                    Ok(k) => collider_override = Some(Some(k)),
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::from(2);
                    }
                },
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--max-hulls" => match next_arg(args, &mut i, "--max-hulls").and_then(|s| {
                s.parse::<usize>()
                    .map_err(|_| format!("invalid --max-hulls '{s}'"))
            }) {
                Ok(v) => max_hulls = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--max-hull-verts" => match next_arg(args, &mut i, "--max-hull-verts").and_then(|s| {
                s.parse::<usize>()
                    .map_err(|_| format!("invalid --max-hull-verts '{s}'"))
            }) {
                Ok(v) => max_hull_verts = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--socket" => match next_arg(args, &mut i, "--socket")
                .and_then(|s| SocketSpec::parse_cli(s).map_err(|e| e.to_string()))
            {
                Ok(sock) => sockets.push(sock),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--tscn" => match next_arg(args, &mut i, "--tscn") {
                Ok(v) => tscn_out = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--manifest" => match next_arg(args, &mut i, "--manifest") {
                Ok(v) => manifest_out = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--json" => json_mode = true,
            other => {
                eprintln!("error: unknown option '{other}' for `compile`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let Some(out_path) = out_path else {
        eprintln!("error: `compile` requires --out <file.glb>");
        return ExitCode::from(2);
    };

    let (loaded, inferred_name) = match load_game_path_or_inline(input, files) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let asset_name = custom_name.unwrap_or(inferred_name);
    let mut opts = CompileOptions::for_engine(engine, asset_name);
    if let Some(p) = pivot {
        opts.pivot = p;
    }
    opts.uv0_mode = uv0_mode;
    if let Some(b) = box_uv {
        opts.box_uv_meters = Some(b);
    }
    if let Some(u) = uv1_override {
        opts.generate_uv1 = u;
    }
    if let Some(r) = uv1_res {
        opts.uv1_res = r;
    }
    if no_tangents {
        opts.generate_tangents = false;
    }
    if bake_ao {
        opts.bake_vcolor = Some(BakeOptions {
            ao_mode,
            ao_rays,
            toon_steps,
            ..BakeOptions::default()
        });
    }
    opts.bake_maps_res = bake_maps_res;
    opts.quantize = quantize;
    opts.unlit = unlit;
    opts.weighted_normals = weighted_normals;
    opts.weighted_normal_power = weighted_normal_power;
    opts.trim_sheet = trim_sheet;
    opts.variants = variants;
    opts.textures = match textures.map(|p| Textures::load(Path::new(&p), files)).transpose() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    opts.optimize_vcache = !no_vcache;
    opts.lod_ratios = lods;
    if let Some(co) = collider_override {
        opts.collider = co;
    }
    opts.max_hulls = max_hulls;
    opts.max_hull_verts = max_hull_verts;
    opts.sockets = sockets;

    let compiled = match loaded {
        LoadedGameInput::Mesh(m) => compile_game_mesh(&m, &opts),
        LoadedGameInput::Scene(s) => compile_game_scene(&s, &opts),
    };
    let compiled = match compiled {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    let p = Path::new(&out_path);
    if let Err(e) = files.write(p, &compiled.glb) {
        eprintln!("error: {e}");
        return ExitCode::from(1);
    }
    let glb_name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("asset.glb");
    if let Some(tp) = &tscn_out {
        let tscn = generate_godot_tscn(
            &compiled.report.asset_name,
            glb_name,
            &compiled.colliders,
            &opts.sockets,
            compiled.report.pivot_offset,
        );
        if let Err(e) = files.write(Path::new(tp), tscn.as_bytes()) {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    }
    if let Some(mp) = &manifest_out {
        let mf = build_asset_manifest(glb_name, &compiled.report, &opts.sockets, None);
        let text = serde_json::to_string_pretty(&mf).unwrap_or_default();
        if let Err(e) = files.write(Path::new(mp), text.as_bytes()) {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    }

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "out": out_path, "report": compiled.report }))
                .unwrap_or_default()
        );
    } else {
        let r = &compiled.report;
        println!(
            "COMPILED {} -> {} ({} bytes, engine={}, tris={}, draws={}, ACMR {:.2}->{:.2}, hulls={}, sockets={})",
            r.asset_name,
            out_path,
            r.glb_bytes,
            r.engine.as_str(),
            r.lod0_triangles,
            r.draw_calls_lod0,
            r.acmr_before,
            r.acmr_after,
            r.collider_report.as_ref().map_or(0, |c| c.hull_count),
            r.socket_names.len()
        );
    }
    ExitCode::SUCCESS
}

fn run_lods(args: &[String], files: &Files) -> ExitCode {
    if args.is_empty() {
        eprintln!("error: `lods` requires <input>");
        return ExitCode::from(2);
    }
    let input = &args[0];
    let mut engine = GameEngine::Godot;
    let mut ratios = vec![0.5, 0.25];
    let mut out_path: Option<String> = None;
    let mut json_mode = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--engine" => match next_arg(args, &mut i, "--engine")
                .and_then(|s| GameEngine::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(e) => engine = e,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--ratios" => match next_arg(args, &mut i, "--ratios").and_then(parse_ratios_csv) {
                Ok(v) if !v.is_empty() => ratios = v,
                Ok(_) => {
                    eprintln!("error: --ratios cannot be empty");
                    return ExitCode::from(2);
                }
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--out" | "-o" => match next_arg(args, &mut i, "--out") {
                Ok(v) => out_path = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--json" => json_mode = true,
            other => {
                eprintln!("error: unknown option '{other}' for `lods`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let (loaded, asset_name) = match load_game_path_or_inline(input, files) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let mesh = match loaded.into_merged_mesh() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let levels = match generate_lod_chain(
        &asset_name,
        &mesh,
        &LodOptions {
            ratios: ratios.clone(),
            engine,
            max_vol_err_pct: Some(15.0),
        },
    ) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    if let Some(out) = &out_path {
        let mut opts = CompileOptions::for_engine(engine, &asset_name);
        opts.lod_ratios = ratios;
        opts.collider = None;
        match compile_game_mesh(&mesh, &opts).and_then(|c| files.write(Path::new(out), &c.glb)) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(1);
            }
        }
    }

    let summaries: Vec<_> = levels.into_iter().map(|l| l.summary).collect();
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "out": out_path, "lods": summaries }))
                .unwrap_or_default()
        );
    } else {
        for s in summaries {
            println!(
                "{:<20} | tris={:<6} | WT={} | vol_err={:.2}% | haus={:.2}% | ACMR {:.2}->{:.2}",
                s.name,
                s.triangle_count,
                if s.watertight { "ok" } else { "NO" },
                s.volume_error_pct,
                s.hausdorff_pct,
                s.acmr_before,
                s.acmr_after
            );
        }
    }
    ExitCode::SUCCESS
}

fn run_collider(args: &[String], files: &Files) -> ExitCode {
    if args.is_empty() {
        eprintln!("error: `collider` requires <input>");
        return ExitCode::from(2);
    }
    let input = &args[0];
    let mut engine = GameEngine::Godot;
    let mut kind = ColliderKind::ConvexDecomp;
    let mut max_hulls = 8usize;
    let mut out_path: Option<String> = None;
    let mut json_mode = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--engine" => match next_arg(args, &mut i, "--engine")
                .and_then(|s| GameEngine::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(e) => engine = e,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--kind" => match next_arg(args, &mut i, "--kind")
                .and_then(|s| ColliderKind::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(k) => kind = k,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--max-hulls" => match next_arg(args, &mut i, "--max-hulls").and_then(|s| {
                s.parse::<usize>()
                    .map_err(|_| format!("invalid --max-hulls '{s}'"))
            }) {
                Ok(v) => max_hulls = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--out" | "-o" => match next_arg(args, &mut i, "--out") {
                Ok(v) => out_path = Some(v.to_string()),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--json" => json_mode = true,
            other => {
                eprintln!("error: unknown option '{other}' for `collider`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let (loaded, asset_name) = match load_game_path_or_inline(input, files) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let mesh = match loaded.into_merged_mesh() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let (_, report) = match generate_colliders_capped(
        &asset_name,
        &mesh,
        kind,
        engine,
        max_hulls,
        0.08,
        DEFAULT_MAX_HULL_VERTS,
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    if let Some(out) = &out_path {
        let mut opts = CompileOptions::for_engine(engine, &asset_name);
        opts.collider = Some(kind);
        opts.max_hulls = max_hulls;
        match compile_game_mesh(&mesh, &opts).and_then(|c| files.write(Path::new(out), &c.glb)) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(1);
            }
        }
    }

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "out": out_path, "report": report }))
                .unwrap_or_default()
        );
    } else {
        println!(
            "COLLIDER [{}] hulls={} visual_vol={:.4} col_vol={:.4} tightness={:.2}x concavity={:.2}",
            report.engine.as_str(),
            report.hull_count,
            report.visual_volume,
            report.collider_volume,
            report.tightness_ratio,
            report.concavity
        );
        for c in &report.colliders {
            println!(
                "  - {:<32} V={:<4} T={:<4} WT={} vol={:.4}",
                c.name,
                c.vertex_count,
                c.triangle_count,
                if c.watertight { "ok" } else { "NO" },
                c.volume
            );
        }
    }
    ExitCode::SUCCESS
}

fn run_batch(args: &[String], files: &Files) -> ExitCode {
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut out_dir: Option<PathBuf> = None;
    let mut engine = GameEngine::Godot;
    let mut jobs = 0usize;
    let mut quantize = false;
    let mut bake_maps_res: Option<u32> = None;
    let mut emit_tscn = false;
    let mut emit_manifest = false;
    let mut run_qa = false;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out-dir" => match next_arg(args, &mut i, "--out-dir") {
                Ok(v) => out_dir = Some(PathBuf::from(v)),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--engine" => match next_arg(args, &mut i, "--engine")
                .and_then(|s| GameEngine::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(e) => engine = e,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--jobs" | "-j" => match next_arg(args, &mut i, "--jobs")
                .and_then(|s| s.parse::<usize>().map_err(|_| format!("invalid --jobs '{s}'")))
            {
                Ok(v) => jobs = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--quantize" => quantize = true,
            "--bake-maps" => match next_arg(args, &mut i, "--bake-maps")
                .and_then(|s| s.parse::<u32>().map_err(|_| format!("invalid --bake-maps '{s}'")))
            {
                Ok(v) => bake_maps_res = Some(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--tscn" => emit_tscn = true,
            "--manifest" => emit_manifest = true,
            "--qa" => run_qa = true,
            "--json" => json_mode = true,
            other if other.starts_with('-') => {
                eprintln!("error: unknown option '{other}' for `batch`");
                return ExitCode::from(2);
            }
            path_arg => {
                let p = PathBuf::from(path_arg);
                if p.is_dir() {
                    match files.list(&p) {
                        Ok(found) => inputs.extend(found.into_iter().filter(|f| {
                            let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("");
                            matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "sculta" | "glb" | "obj" | "stl" | "3mf"
                            )
                        })),
                        Err(e) => {
                            eprintln!("error: {e}");
                            return ExitCode::from(1);
                        }
                    }
                } else {
                    inputs.push(p);
                }
            }
        }
        i += 1;
    }

    let Some(out_dir) = out_dir else {
        eprintln!("error: `batch` requires --out-dir <dir>");
        return ExitCode::from(2);
    };
    inputs.sort();
    let mut tpl = CompileOptions::for_engine(engine, "asset");
    tpl.quantize = quantize;
    tpl.bake_maps_res = bake_maps_res;

    let report = match batch_compile_paths(
        &inputs,
        &out_dir,
        &BatchOptions {
            compile_template: tpl,
            jobs,
            emit_tscn,
            emit_manifest,
            run_qa,
            files: files.clone(),
        },
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        println!(
            "BATCH {}/{} ok (failed={}, qa_failed={}, jobs={}, {:.1} ms, {:.1} meshes/s)",
            report.succeeded,
            report.total,
            report.failed,
            report.qa_failed,
            report.jobs,
            report.elapsed_ms,
            report.meshes_per_sec
        );
    }
    if report.failed > 0 {
        ExitCode::from(1)
    } else if report.qa_failed > 0 {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    }
}

/// Take every `--root DIR` out of `args`, whichever command it follows.
fn take_roots(args: &mut Vec<String>) -> Result<Files, String> {
    let dirs = fs_roots::parse_roots_from(args.iter(), fs_roots::root_env()?)?;
    let mut value_follows = false;
    args.retain(|a| {
        let is_root = std::mem::take(&mut value_follows) || a == "--root" || a.starts_with("--root=");
        value_follows = a == "--root";
        !is_root
    });
    Ok(Files::within(&dirs))
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let files = match take_roots(&mut args) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_help();
        return ExitCode::SUCCESS;
    }
    match args[0].as_str() {
        "-V" | "--version" => {
            println!("sculta-gamedev {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "--mcp" => match mcp::serve_stdio(&files) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("mcp error: {e}");
                ExitCode::from(1)
            }
        },
        "presets" => run_presets(&args[1..]),
        "check" => run_check(&args[1..], &files),
        "compile" => run_compile(&args[1..], &files),
        "lods" => run_lods(&args[1..], &files),
        "collider" => run_collider(&args[1..], &files),
        "batch" => run_batch(&args[1..], &files),
        "split" => run_split(&args[1..], &files),
        other => {
            eprintln!("error: unknown subcommand '{other}' (run `sculta-gamedev --help`)");
            ExitCode::from(2)
        }
    }
}

fn load_trim_sheet_arg(spec: &str, files: &Files) -> Result<TrimSheetLayout, String> {
    if spec.eq_ignore_ascii_case("ultimate") || spec.eq_ignore_ascii_case("default") {
        return Ok(TrimSheetLayout::ultimate_preset());
    }
    let raw = if spec.trim_start().starts_with('{') {
        spec.to_string()
    } else {
        files
            .read_text(Path::new(spec))
            .map_err(|e| format!("trim sheet: {e}"))?
    };
    TrimSheetLayout::from_json_str(&raw).map_err(|e| e.to_string())
}

fn run_split(args: &[String], files: &Files) -> ExitCode {
    if args.is_empty() {
        eprintln!("error: `split` requires <kit.sculta>");
        return ExitCode::from(2);
    }
    let input = &args[0];
    let mut out_dir: Option<PathBuf> = None;
    let mut engine = GameEngine::Godot;
    let mut pivot: Option<PivotMode> = None;
    let mut uv0_mode = Uv0Mode::Box;
    let mut trim_sheet: Option<TrimSheetLayout> = None;
    let mut weighted_normals = false;
    let mut quantize = false;
    let mut lods: Vec<f64> = Vec::new();
    let mut collider_override: Option<Option<ColliderKind>> = None;
    let mut variants: Vec<MaterialVariant> = Vec::new();
    let mut jobs: usize = 0;
    let mut emit_tscn = false;
    let mut emit_manifest = false;
    let mut json_mode = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--out-dir" | "-o" => match next_arg(args, &mut i, "--out-dir") {
                Ok(v) => out_dir = Some(PathBuf::from(v)),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--engine" => match next_arg(args, &mut i, "--engine")
                .and_then(|s| GameEngine::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(e) => engine = e,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--pivot" => match next_arg(args, &mut i, "--pivot")
                .and_then(|s| PivotMode::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(p) => pivot = Some(p),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--uv0-mode" => match next_arg(args, &mut i, "--uv0-mode")
                .and_then(|s| Uv0Mode::from_str(s).map_err(|e| e.to_string()))
            {
                Ok(m) => uv0_mode = m,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--palette-uv" => uv0_mode = Uv0Mode::Palette,
            "--trim-sheet" => match next_arg(args, &mut i, "--trim-sheet")
                .and_then(|s| load_trim_sheet_arg(s, files))
            {
                Ok(l) => {
                    uv0_mode = Uv0Mode::TrimSheet;
                    trim_sheet = Some(l);
                }
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--weighted-normals" => weighted_normals = true,
            "--quantize" => quantize = true,
            "--lods" => match next_arg(args, &mut i, "--lods").and_then(parse_ratios_csv) {
                Ok(v) => lods = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--collider" => match next_arg(args, &mut i, "--collider") {
                Ok(s) if s.eq_ignore_ascii_case("none") => collider_override = Some(None),
                Ok(s) => match ColliderKind::from_str(s) {
                    Ok(k) => collider_override = Some(Some(k)),
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::from(2);
                    }
                },
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--variant" => match next_arg(args, &mut i, "--variant")
                .and_then(|s| parse_variant_spec(s).map_err(|e| e.to_string()))
            {
                Ok(v) => variants.push(v),
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--jobs" | "-j" => match next_arg(args, &mut i, "--jobs")
                .and_then(|s| s.parse::<usize>().map_err(|_| format!("invalid --jobs '{s}'")))
            {
                Ok(v) => jobs = v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            },
            "--tscn" => emit_tscn = true,
            "--manifest" => emit_manifest = true,
            "--json" => json_mode = true,
            other => {
                eprintln!("error: unknown option '{other}' for `split`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let Some(out_dir) = out_dir else {
        eprintln!("error: `split` requires --out-dir <dir>");
        return ExitCode::from(2);
    };

    let (loaded, _) = match load_game_path_or_inline(input, files) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let LoadedGameInput::Scene(scene) = loaded else {
        eprintln!("error: `split` requires a multi-part .sculta scene script");
        return ExitCode::from(1);
    };

    let mut tpl = CompileOptions::for_engine(engine, "part");
    if let Some(p) = pivot {
        tpl.pivot = p;
    }
    tpl.uv0_mode = uv0_mode;
    tpl.trim_sheet = trim_sheet;
    tpl.weighted_normals = weighted_normals;
    tpl.quantize = quantize;
    tpl.lod_ratios = lods;
    if let Some(co) = collider_override {
        tpl.collider = co;
    }
    tpl.variants = variants;

    let report = match split_kit_scene(
        &scene,
        &out_dir,
        &SplitKitOptions {
            compile_template: tpl,
            jobs,
            emit_tscn,
            emit_manifest,
            files: files.clone(),
        },
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        println!(
            "SPLIT {}/{} parts -> {} (jobs={}, {:.1} ms, manifest={})",
            report.succeeded,
            report.total_parts,
            out_dir.display(),
            report.jobs,
            report.elapsed_ms,
            report.kit_manifest
        );
    }
    if report.failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
