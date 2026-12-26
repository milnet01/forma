//! Randomized fuzzing & performance benchmark suite for `sculta-gamedev`.
//!
//! Run fuzzing + benchmarks in release mode:
//! ```bash
//! cargo test --release -p sculta-gamedev --test fuzz_and_bench -- --nocapture
//! ```

use sculta_core::math::Vec3;
use sculta_core::primitives::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
use sculta_core::{Material, MeshInvariants, PolyMesh, Scene};
use sculta_gamedev::{
    analyze_vertex_cache, audit_game_mesh, audit_game_scene, bake_vertex_colors,
    build_vertex_fetch_remap, compile_game_mesh, compile_game_scene, compute_triangle_tangents,
    convex_hull_3d, generate_colliders, generate_lightmap_uv1, generate_lod_chain, mcp,
    measure_texel_density, optimize_vertex_cache, project_box_uv0, BakeOptions, ColliderKind,
    CompileOptions, GameEngine, LodOptions, PivotMode, QaOptions, SocketSpec, Uv0Mode,
};
use sculta_lang::{eval_script, Dialect};
use serde_json::{json, Value};
use std::str::FromStr;
use std::time::Instant;

/// Deterministic xorshift64* PRNG (zero external deps, 100% reproducible across platforms).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn f64_range(&mut self, lo: f64, hi: f64) -> f64 {
        let u = (self.next_u64() >> 11) as f64 / ((1_u64 << 53) as f64);
        lo + (hi - lo) * u
    }

    fn usize_range(&mut self, lo: usize, hi_exclusive: usize) -> usize {
        if hi_exclusive <= lo {
            return lo;
        }
        lo + (self.next_u64() as usize) % (hi_exclusive - lo)
    }
}

fn verify_glb_binary_and_buffers(glb: &[u8]) -> Value {
    assert!(glb.len() >= 28, "GLB shorter than header");
    assert_eq!(&glb[0..4], b"glTF", "bad GLB magic");
    let version = u32::from_le_bytes([glb[4], glb[5], glb[6], glb[7]]);
    assert_eq!(version, 2, "expected glTF 2.0");
    let total_len = u32::from_le_bytes([glb[8], glb[9], glb[10], glb[11]]) as usize;
    assert_eq!(total_len, glb.len(), "GLB header length mismatch");
    assert_eq!(total_len % 4, 0, "GLB total length not 4-byte aligned");

    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    assert_eq!(&glb[16..20], b"JSON");
    assert_eq!(json_len % 4, 0, "JSON chunk not 4-byte aligned");
    let json_val: Value =
        serde_json::from_slice(&glb[20..20 + json_len]).expect("valid glTF JSON");

    let bin_hdr = 20 + json_len;
    let bin_len = u32::from_le_bytes([
        glb[bin_hdr],
        glb[bin_hdr + 1],
        glb[bin_hdr + 2],
        glb[bin_hdr + 3],
    ]) as usize;
    assert_eq!(&glb[bin_hdr + 4..bin_hdr + 8], b"BIN\0");
    assert_eq!(bin_hdr + 8 + bin_len, glb.len(), "BIN chunk length mismatch");
    let bin = &glb[bin_hdr + 8..];

    // Scan every FLOAT accessor in the binary buffer to guarantee zero NaN / Inf values!
    let bvs = json_val["bufferViews"]
        .as_array()
        .expect("bufferViews array");
    let accs = json_val["accessors"].as_array().expect("accessors array");
    for (ai, acc) in accs.iter().enumerate() {
        let bv_idx = acc["bufferView"].as_u64().expect("bufferView idx") as usize;
        let bv = &bvs[bv_idx];
        let offset = bv["byteOffset"].as_u64().expect("byteOffset") as usize;
        let len = bv["byteLength"].as_u64().expect("byteLength") as usize;
        assert!(
            offset + len <= bin.len(),
            "accessor {ai} out of BIN bounds"
        );
        if acc["componentType"].as_u64() == Some(5126) {
            for chunk in bin[offset..offset + len].as_chunks::<4>().0 {
                let f = f32::from_le_bytes(*chunk);
                assert!(f.is_finite(), "non-finite float {f} in accessor {ai}");
            }
        }
    }

    json_val
}

fn random_mesh(rng: &mut Rng, idx: usize) -> PolyMesh {
    let mut m = match idx % 6 {
        0 => {
            let sx = rng.f64_range(0.05, 8.0);
            let sy = rng.f64_range(0.05, 8.0);
            let sz = rng.f64_range(0.05, 8.0);
            make_box(sx, sy, sz, 1)
        }
        1 => {
            let r = rng.f64_range(0.08, 3.0);
            let h = rng.f64_range(0.08, 5.0);
            let segs = rng.usize_range(6, 28);
            make_cylinder(r, h, segs, 1)
        }
        2 => {
            let rb = rng.f64_range(0.1, 2.5);
            let rt = if rng.usize_range(0, 2) == 0 {
                0.0
            } else {
                rng.f64_range(0.05, rb)
            };
            let h = rng.f64_range(0.1, 4.0);
            let segs = rng.usize_range(5, 24);
            make_cone(rb, rt, h, segs, 1)
        }
        3 => {
            let r = rng.f64_range(0.1, 3.0);
            let u = rng.usize_range(8, 22);
            let v = rng.usize_range(6, 14);
            make_sphere(r, u, v, 1)
        }
        4 => {
            let maj = rng.f64_range(0.5, 3.0);
            let min = rng.f64_range(0.08, maj * 0.45);
            let ms = rng.usize_range(10, 22);
            let ns = rng.usize_range(6, 14);
            make_torus(maj, min, ms, ns, 1)
        }
        _ => {
            // Concave CSG notch / archway via Sculta-Pipe
            let w = rng.f64_range(1.2, 3.5);
            let d = rng.f64_range(0.4, 2.0);
            let h = rng.f64_range(1.2, 3.5);
            let cw = w * rng.f64_range(0.35, 0.65);
            let ch = h * rng.f64_range(0.4, 0.7);
            let script = format!(
                "p = box({w:.3}, {d:.3}, {h:.3}) | cut(box({cw:.3}, {:.3}, {ch:.3}) | move(0, 0, {:.3}))",
                d * 1.6,
                -0.5 * (h - ch) - 0.05
            );
            let mut s = Scene::new();
            if eval_script(&mut s, Dialect::Pipe, &script).is_ok() {
                s.get_part("p")
                    .map(|p| (**p).clone())
                    .unwrap_or_else(|_| make_box(w, d, h, 1))
            } else {
                make_box(w, d, h, 1)
            }
        }
    };

    // Random offset & material
    let ox = rng.f64_range(-4.0, 4.0);
    let oy = rng.f64_range(-4.0, 4.0);
    let oz = rng.f64_range(-4.0, 4.0);
    for v in &mut m.verts {
        *v += Vec3::new(ox, oy, oz);
    }
    m.materials = vec![Material {
        name: format!("mat_{idx}"),
        color: [
            rng.f64_range(0.1, 1.0) as f32,
            rng.f64_range(0.1, 1.0) as f32,
            rng.f64_range(0.1, 1.0) as f32,
            1.0,
        ],
        metallic: rng.f64_range(0.0, 1.0) as f32,
        roughness: rng.f64_range(0.1, 0.95) as f32,
        ..Material::default()
    }];
    m
}

#[test]
fn fuzz_150_randomized_game_assets_zero_panics_zero_nans() {
    let mut rng = Rng::new(0xF02A_6A3E_D370_2026);
    let engines = GameEngine::ALL;
    let pivots = [
        PivotMode::Keep,
        PivotMode::BottomCenter,
        PivotMode::Center,
        PivotMode::BottomCorner,
    ];
    let colliders = [
        None,
        Some(ColliderKind::Box),
        Some(ColliderKind::Sphere),
        Some(ColliderKind::Capsule),
        Some(ColliderKind::ConvexHull),
        Some(ColliderKind::ConvexDecomp),
    ];

    let start = Instant::now();
    let mut total_glb_bytes = 0usize;
    let mut total_tris = 0usize;
    let mut total_hulls = 0usize;

    for i in 0..150 {
        let mesh = random_mesh(&mut rng, i);
        let engine = engines[rng.usize_range(0, engines.len())];
        let pivot = pivots[rng.usize_range(0, pivots.len())];
        let collider = colliders[rng.usize_range(0, colliders.len())];

        let mut opts = CompileOptions::for_engine(engine, format!("fuzz_{i}"));
        opts.pivot = pivot;
        opts.uv0_mode = if i % 3 == 0 {
            Uv0Mode::Atlas
        } else {
            Uv0Mode::Box
        };
        opts.box_uv_meters = Some(rng.f64_range(0.25, 4.0));
        opts.generate_uv1 = i % 2 == 0;
        opts.uv1_res = if i % 3 == 0 { 256 } else { 512 };
        opts.generate_tangents = i % 3 != 0;
        opts.quantize = i % 2 == 1;
        opts.unlit = i % 5 == 0;
        opts.collider = collider;
        opts.max_hulls = rng.usize_range(2, 7);
        opts.lod_ratios = if i % 4 == 0 { vec![0.5] } else { Vec::new() };
        if i % 3 == 0 {
            opts.bake_vcolor = Some(BakeOptions {
                ao_rays: 6,
                toon_steps: if i % 6 == 0 { Some(3) } else { None },
                ..BakeOptions::default()
            });
        }
        if i % 4 == 1 {
            opts.sockets.push(SocketSpec {
                name: format!("Mount_{i}"),
                position: [
                    rng.f64_range(-1.0, 1.0),
                    rng.f64_range(-1.0, 1.0),
                    rng.f64_range(-1.0, 1.0),
                ],
            });
        }

        let compiled = compile_game_mesh(&mesh, &opts).expect("fuzz compile must succeed");
        let glb_json = verify_glb_binary_and_buffers(&compiled.glb);

        if let Some(uv1_rep) = &compiled.report.lightmap_uv1 {
            assert!(
                uv1_rep.in_unit_bounds,
                "fuzz #{i}: UV1 exceeded [0,1]^2"
            );
            assert_eq!(
                uv1_rep.overlapping_charts, 0,
                "fuzz #{i}: UV1 had overlapping charts"
            );
        }

        // Verify Godot node naming invariant under fuzzing
        if engine == GameEngine::Godot && collider.is_some() {
            let nodes = glb_json["nodes"].as_array().expect("nodes");
            assert!(
                nodes.iter().any(|n| n["name"]
                    .as_str()
                    .is_some_and(|s| s.ends_with("-convcolonly"))),
                "fuzz #{i}: Godot collider missing node-level -convcolonly"
            );
        }

        // Verify QA gate never panics on random assets
        let qa = audit_game_mesh(&mesh, &QaOptions::for_engine(engine)).expect("qa audit");
        assert_eq!(qa.checks.len(), 8);

        total_glb_bytes += compiled.glb.len();
        total_tris += compiled.report.lod0_triangles;
        total_hulls += compiled
            .report
            .collider_report
            .as_ref()
            .map_or(0, |c| c.hull_count);
    }

    println!(
        "[FUZZ] 150 randomized end-to-end game compiles passed in {:.1} ms (total_tris={}, total_hulls={}, total_glb={:.2} MB, 0 panics, 0 NaNs)",
        start.elapsed().as_secs_f64() * 1000.0,
        total_tris,
        total_hulls,
        total_glb_bytes as f64 / (1024.0 * 1024.0)
    );
}

#[test]
fn fuzz_convex_hull_3d_point_clouds_and_degenerates() {
    let mut rng = Rng::new(0xC0AC_D001_55AA_9911);

    // 1. Degenerate / tiny inputs must never panic
    assert!(convex_hull_3d(&[]).is_none());
    assert!(convex_hull_3d(&[Vec3::ZERO; 10]).is_none());
    assert!(convex_hull_3d(&[
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(3.0, 0.0, 0.0),
    ])
    .is_none());

    // Coplanar quad -> thin watertight slab
    let coplanar = convex_hull_3d(&[
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    ])
    .expect("coplanar slab");
    assert!(MeshInvariants::compute(&coplanar).is_valid_solid());

    // 2. 100 random 3D point clouds (including duplicates, negative coords, and extreme scales)
    let start = Instant::now();
    for trial in 0..100 {
        let count = rng.usize_range(8, 120);
        let scale = if trial % 10 == 0 {
            0.01
        } else if trial % 10 == 1 {
            50.0
        } else {
            1.0
        };
        let mut pts = Vec::with_capacity(count);
        for _ in 0..count {
            pts.push(Vec3::new(
                rng.f64_range(-scale, scale),
                rng.f64_range(-scale, scale),
                rng.f64_range(-scale, scale),
            ));
        }
        // Inject intentional duplicates
        pts.push(pts[0]);
        pts.push(pts[count / 2]);

        let hull = convex_hull_3d(&pts).expect("random 3D cloud hull");
        let inv = MeshInvariants::compute(&hull);
        assert!(
            inv.is_valid_solid(),
            "hull trial #{trial} not watertight: NM={} B={}",
            inv.non_manifold_edges,
            inv.boundary_edges
        );
        assert!(inv.volume > 0.0, "hull trial #{trial} non-positive volume");

        // Every original point must lie inside or on every hull face (within tiny tolerance)
        let tol = scale * 1e-3;
        for (fi, f) in hull.faces.iter().enumerate() {
            let n = hull.face_normal(fi).normalized();
            let a = hull.verts[f.verts[0]];
            for &p in &pts {
                let signed_dist = (p - a).dot(n);
                assert!(
                    signed_dist <= tol,
                    "trial #{trial}: point outside hull face {fi} by {signed_dist}"
                );
            }
        }
    }

    println!(
        "[FUZZ] 100 random 3D convex hulls verified (100% watertight + containment invariant) in {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
}

#[test]
fn fuzz_malformed_cli_and_mcp_inputs_never_panic() {
    let bad_tokens = [
        "",
        " ",
        "godot42",
        "ue6",
        "../../etc/passwd",
        "a=1,2",
        "=1,2,3",
        "Sock=NaN,0,0",
        "Sock=1,foo,3",
        "\0\n\r",
    ];
    for tok in bad_tokens {
        let _ = GameEngine::from_str(tok);
        let _ = PivotMode::from_str(tok);
        let _ = ColliderKind::from_str(tok);
        let _ = SocketSpec::parse_cli(tok);
    }

    // Malformed MCP payloads
    let bad_reqs = [
        json!({}),
        json!({"id": 1, "method": "unknown/method"}),
        json!({"id": 2, "method": "tools/call", "params": {"name": "gamedev_compile", "arguments": {}}}),
        json!({"id": 3, "method": "tools/call", "params": {"name": "gamedev_check", "arguments": {"input": "??? invalid syntax ???"}}}),
        json!({"id": 4, "method": "tools/call", "params": {"name": "gamedev_collider", "arguments": {"input": "b = box(1,1,1)", "kind": "invalid"}}}),
        json!({"id": 5, "method": "tools/call", "params": {"name": "gamedev_lods", "arguments": {"input": "b = box(1,1,1)", "ratios": [2.5]}}}),
    ];
    for req in bad_reqs {
        let resp = mcp::handle_request(&req, &sculta_gamedev::Files::default());
        assert!(resp.is_some() || req.get("id").is_none());
    }
    println!("[FUZZ] Malformed CLI/parser & MCP JSON-RPC inputs handled safely (0 panics)");
}

#[test]
fn benchmark_gamedev_pipeline_suite() {
    struct BenchAsset {
        label: &'static str,
        script: &'static str,
        engine: GameEngine,
        collider: ColliderKind,
        lods: &'static [f64],
        bake_ao: bool,
    }

    let assets = [
        BenchAsset {
            label: "modular_crate",
            script: r#"
                body = box(1.2, 1.2, 1.2) | bevel("all", 0.05) | move(0, 0, 0.6) | mat("olive_steel", color=(0.28, 0.34, 0.25), metallic=0.6, roughness=0.45)
                band = box(1.26, 1.26, 0.16) | move(0, 0, 0.6) | mat("trim_dark", color=(0.14, 0.16, 0.18), metallic=0.85, roughness=0.35)
            "#,
            engine: GameEngine::Godot,
            collider: ColliderKind::Box,
            lods: &[0.5],
            bake_ao: true,
        },
        BenchAsset {
            label: "gatehouse_archway",
            script: r#"
                arch = box(3.2, 0.8, 3.0) | cut(box(1.8, 1.2, 2.2) | move(0, 0, -0.4)) | move(0, 0, 1.5) | mat("stone", color=(0.56, 0.54, 0.50), metallic=0.05, roughness=0.85)
                capstone = box(3.5, 1.0, 0.35) | bevel("all", 0.04) | move(0, 0, 3.15) | mat("trim_stone", color=(0.68, 0.65, 0.60), metallic=0.05, roughness=0.75)
            "#,
            engine: GameEngine::Unreal,
            collider: ColliderKind::ConvexDecomp,
            lods: &[0.5, 0.25],
            bake_ao: true,
        },
        BenchAsset {
            label: "mech_turret",
            script: r#"
                base = cyl(0.9, 0.45, 24) | move(0, 0, 0.225) | mat("gunmetal", color=(0.24, 0.27, 0.31), metallic=0.85, roughness=0.32)
                housing = box(1.1, 1.3, 0.7) | bevel("all", 0.06) | move(0, 0, 0.80) | mat("armor", color=(0.38, 0.45, 0.52), metallic=0.75, roughness=0.38)
                barrel_l = cyl(0.11, 1.4, 16) | rot(90, 0, 0) | move(-0.26, 1.15, 0.82) | mat("barrel", color=(0.18, 0.19, 0.21), metallic=0.92, roughness=0.24)
                barrel_r = cyl(0.11, 1.4, 16) | rot(90, 0, 0) | move(0.26, 1.15, 0.82) | mat("barrel", color=(0.18, 0.19, 0.21), metallic=0.92, roughness=0.24)
                visor = box(0.7, 0.12, 0.22) | move(0, 0.64, 0.92) | mat("visor", color=(0.15, 0.85, 0.95), emissive=(0.15, 0.85, 0.95), emissive_strength=2.5, roughness=0.15)
            "#,
            engine: GameEngine::Godot,
            collider: ColliderKind::ConvexDecomp,
            lods: &[0.5, 0.25],
            bake_ao: true,
        },
        BenchAsset {
            label: "torus_relic_hi",
            script: r#"
                ring = torus(1.0, 0.28, 36) | move(0, 0, 1.3) | mat("gold", color=(0.92, 0.74, 0.24), metallic=0.95, roughness=0.22)
                pedestal = cyl(0.75, 0.35, 32) | move(0, 0, 0.175) | mat("obsidian", color=(0.12, 0.13, 0.16), metallic=0.2, roughness=0.45)
            "#,
            engine: GameEngine::Unity,
            collider: ColliderKind::ConvexDecomp,
            lods: &[0.5, 0.25],
            bake_ao: true,
        },
        BenchAsset {
            label: "sci_fi_beacon_2k",
            script: r#"
                dome = sphere(0.95, 32) | move(0, 0, 1.35) | mat("ceramic", color=(0.86, 0.88, 0.92), metallic=0.15, roughness=0.30)
                ring = torus(1.15, 0.18, 32) | move(0, 0, 1.35) | mat("cobalt", color=(0.18, 0.48, 0.88), metallic=0.82, roughness=0.25)
                base = cyl(0.85, 0.45, 32) | move(0, 0, 0.225) | mat("slate", color=(0.22, 0.24, 0.28), metallic=0.75, roughness=0.40)
            "#,
            engine: GameEngine::ThreeJs,
            collider: ColliderKind::ConvexHull,
            lods: &[0.5, 0.25],
            bake_ao: true,
        },
    ];

    println!("\n=== sculta-gamedev Pipeline Benchmark Suite (Fast-SDF-AO + Hullyeah UV/LOD/Hull + Quantized GLB) ===");
    println!(
        "{:<18} | {:>5} | {:>4} | {:>6} | {:>12} | {:>6} | {:>6} | {:>11} | {:>9} | {:>5} | {:>11}",
        "asset",
        "tris",
        "drw",
        "ao_ms",
        "uv1_cov/ch",
        "col_ms",
        "lod_ms",
        "acmr",
        "lod_haus%",
        "hulls",
        "glb_kb/q"
    );
    println!("{}", "-".repeat(122));

    let mut json_rows = Vec::new();

    for a in &assets {
        let mut scene = Scene::new();
        eval_script(&mut scene, Dialect::Pipe, a.script).expect("eval benchmark asset");
        let names = scene.part_names();
        let mut refs = Vec::with_capacity(names.len());
        for n in &names {
            refs.push(scene.get_part(n).expect("part").as_ref());
        }
        let merged = sculta_gamedev::merge_parts_non_boolean(&refs);

        // Stage 1: UV0
        let t0 = Instant::now();
        let uv0 = project_box_uv0(&merged, 1.0);
        let uv0_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let td = measure_texel_density(&merged, &uv0, 1024);

        // Stage 2: Lightmap UV1
        let t1 = Instant::now();
        let (_uv1, uv1_rep) = generate_lightmap_uv1(&merged, 512, 4.0);
        let uv1_ms = t1.elapsed().as_secs_f64() * 1000.0;

        // Stage 3: Forsyth vcache + tangents
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs_flat = Vec::new();
        let mut indices = Vec::new();
        let cn = merged.compute_corner_normals();
        for (fi, f) in merged.faces.iter().enumerate() {
            for [c0, c1, c2] in merged.triangulate_face_corners(fi) {
                for ci in [c0, c1, c2] {
                    let p = merged.verts[f.verts[ci]];
                    let n = cn[fi][ci];
                    positions.push([p.x as f32, p.z as f32, -p.y as f32]);
                    normals.push([n.x as f32, n.z as f32, -n.y as f32]);
                    uvs_flat.push(uv0[fi][ci]);
                    indices.push((positions.len() - 1) as u32);
                }
            }
        }
        let _tans = compute_triangle_tangents(&positions, &normals, &uvs_flat, &indices);
        // Also benchmark Forsyth on indexed vertex buffer (shared vertices)
        let mut shared_idx = Vec::new();
        for (fi, f) in merged.faces.iter().enumerate() {
            for [c0, c1, c2] in merged.triangulate_face_corners(fi) {
                shared_idx.push(f.verts[c0] as u32);
                shared_idx.push(f.verts[c1] as u32);
                shared_idx.push(f.verts[c2] as u32);
            }
        }
        let vc_before = analyze_vertex_cache(&shared_idx, merged.verts.len(), 32);
        let t2 = Instant::now();
        let vc_opt = optimize_vertex_cache(&shared_idx, merged.verts.len());
        let (vc_remap, new_to_old) = build_vertex_fetch_remap(&vc_opt, merged.verts.len());
        let vc_ms = t2.elapsed().as_secs_f64() * 1000.0;
        let vc_after = analyze_vertex_cache(&vc_remap, new_to_old.len(), 32);

        // Stage 4: Raycast AO vertex colors
        let t3 = Instant::now();
        let _vcol = bake_vertex_colors(&merged, &BakeOptions::default());
        let ao_ms = t3.elapsed().as_secs_f64() * 1000.0;

        // Stage 5: Colliders
        let t4 = Instant::now();
        let (_cols, col_rep) =
            generate_colliders(a.label, &merged, a.collider, a.engine, 8, 0.08).expect("collider");
        let col_ms = t4.elapsed().as_secs_f64() * 1000.0;

        // Stage 6: LODs
        let t5 = Instant::now();
        let lods = generate_lod_chain(
            a.label,
            &merged,
            &LodOptions {
                ratios: a.lods.to_vec(),
                engine: a.engine,
                max_vol_err_pct: Some(15.0),
            },
        )
        .expect("lods");
        let lod_ms = t5.elapsed().as_secs_f64() * 1000.0;

        // Full end-to-end compile_game_scene + QA gate
        let mut opts = CompileOptions::for_engine(a.engine, a.label);
        opts.collider = Some(a.collider);
        opts.lod_ratios = a.lods.to_vec();
        if a.bake_ao {
            opts.bake_vcolor = Some(BakeOptions::default());
        }
        let t_full = Instant::now();
        let compiled = compile_game_scene(&scene, &opts).expect("full compile");
        let full_ms = t_full.elapsed().as_secs_f64() * 1000.0;
        let mut q_opts = opts;
        q_opts.quantize = true;
        let compiled_q = compile_game_scene(&scene, &q_opts).expect("quantized compile");
        let qa = audit_game_scene(&scene, &QaOptions::for_engine(a.engine)).expect("qa");
        assert!(qa.passed, "benchmark asset {} should pass QA", a.label);

        let _ = verify_glb_binary_and_buffers(&compiled.glb);
        let _ = verify_glb_binary_and_buffers(&compiled_q.glb);

        let max_haus = lods
            .iter()
            .map(|l| l.summary.hausdorff_pct)
            .fold(0.0_f64, f64::max);
        println!(
            "{:<18} | {:>5} | {:>4} | {:>6.2} | {:>5.1}%/{:>4}ch | {:>6.2} | {:>6.2} | {:>4.2} -> {:>4.2} | {:>8.2}% | {:>5} | {:>5.1}/{:>4.1}q",
            a.label,
            compiled.report.lod0_triangles,
            compiled.report.draw_calls_lod0,
            ao_ms,
            uv1_rep.utilization * 100.0,
            uv1_rep.chart_count,
            col_ms,
            lod_ms,
            vc_before.acmr,
            vc_after.acmr,
            max_haus,
            col_rep.hull_count,
            compiled.glb.len() as f64 / 1024.0,
            compiled_q.glb.len() as f64 / 1024.0
        );

        json_rows.push(json!({
            "asset": a.label,
            "engine": a.engine.as_str(),
            "tris": compiled.report.lod0_triangles,
            "draws": compiled.report.draw_calls_lod0,
            "uv0_ms": uv0_ms,
            "uv1_ms": uv1_ms,
            "uv1_util": uv1_rep.utilization,
            "uv1_charts": uv1_rep.chart_count,
            "uv1_texel_cv": uv1_rep.texel_cv,
            "texel_variance": td.variance_ratio,
            "vc_ms": vc_ms,
            "acmr_before": vc_before.acmr,
            "acmr_after": vc_after.acmr,
            "atvr_after": vc_after.atvr,
            "ao_ms": ao_ms,
            "col_ms": col_ms,
            "lod_ms": lod_ms,
            "lod_max_hausdorff_pct": max_haus,
            "lod_max_vol_err_pct": lods.iter().map(|l| l.summary.volume_error_pct).fold(0.0_f64, f64::max),
            "full_compile_ms": full_ms,
            "hulls": col_rep.hull_count,
            "tightness": col_rep.tightness_ratio,
            "concavity": col_rep.concavity,
            "lod_tris": lods.iter().map(|l| l.summary.triangle_count).collect::<Vec<_>>(),
            "glb_kb": compiled.glb.len() as f64 / 1024.0,
            "glb_quant_kb": compiled_q.glb.len() as f64 / 1024.0
        }));
    }

    println!(
        "BENCH_JSON: {}",
        serde_json::to_string(&json_rows).expect("bench json")
    );
}
