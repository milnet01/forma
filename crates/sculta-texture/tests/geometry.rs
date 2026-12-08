//! INV-5: texturing never changes geometry (triangle count and per-part world bounds).

mod common;

use common::*;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
use sculta_texture::glb::{list, Glb};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Bounds = ([f64; 3], [f64; 3]);

fn core_export(script: &str, scene_mode: bool) -> Glb {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(&mut scene, Dialect::Pipe, script).expect("script runs");
    let bytes = if scene_mode {
        scene.export_scene_glb_bytes(true)
    } else {
        scene.export_part_glb_bytes(None)
    }
    .expect("core export");
    Glb::parse(&bytes).expect("parses")
}

fn trs_matrix(node: &Value) -> [[f64; 4]; 4] {
    let f = |k: &str, i: usize, d: f64| node[k][i].as_f64().unwrap_or(d);
    let [x, y, z, w] = [
        f("rotation", 0, 0.0),
        f("rotation", 1, 0.0),
        f("rotation", 2, 0.0),
        f("rotation", 3, 1.0),
    ];
    let s = [f("scale", 0, 1.0), f("scale", 1, 1.0), f("scale", 2, 1.0)];
    let r = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let mut m = [
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for row in 0..3 {
        for col in 0..3 {
            m[row][col] = r[row][col] * s[col];
        }
        m[row][3] = f("translation", row, 0.0);
    }
    m
}

fn mul(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

/// Total triangles, and world bounds per node name, skipping decal nodes.
fn geometry(glb: &Glb) -> (usize, BTreeMap<String, Bounds>) {
    let ident = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut stack: Vec<(usize, [[f64; 4]; 4])> = list(&glb.json["scenes"][0], "nodes")
        .iter()
        .map(|n| (n.as_u64().expect("node") as usize, ident))
        .collect();
    let mut tris = 0;
    let mut bounds = BTreeMap::new();
    while let Some((ni, parent)) = stack.pop() {
        let node = &glb.json["nodes"][ni];
        let name = node["name"].as_str().unwrap_or("").to_string();
        if name.starts_with("decal_") {
            continue;
        }
        let m = mul(&parent, &trs_matrix(node));
        for c in list(node, "children") {
            stack.push((c.as_u64().expect("child") as usize, m));
        }
        let Some(mesh) = node["mesh"].as_u64() else {
            continue;
        };
        for p in list(&glb.json["meshes"][mesh as usize], "primitives") {
            tris += p["indices"].as_u64().map_or(0, |a| {
                glb.json["accessors"][a as usize]["count"]
                    .as_u64()
                    .unwrap_or(0)
            }) as usize
                / 3;
            let pos = attr(glb, p, "POSITION", 3);
            let b = bounds
                .entry(name.clone())
                .or_insert(([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]));
            for v in pos.chunks_exact(3) {
                for (r, row) in m.iter().take(3).enumerate() {
                    let w = row[0] * f64::from(v[0])
                        + row[1] * f64::from(v[1])
                        + row[2] * f64::from(v[2])
                        + row[3];
                    b.0[r] = b.0[r].min(w);
                    b.1[r] = b.1[r].max(w);
                }
            }
        }
    }
    (tris, bounds)
}

fn assert_same_geometry(name: &str, script: &str, scene_mode: bool) {
    let set = json!({ "materials": { "stone": { "base": "base.png", "normal": "normal.png", "tile": 0.3 } },
        "decals": [{ "name": "d", "image": "half_alpha.png", "at": [0, -0.5, 0], "normal": [0, -1, 0], "size": [0.2, 0.2] }] });
    let mut req = request(script, set, scratch(&format!("geom-{name}")).join("a.glb"));
    req.scene = scene_mode;
    let (_, textured) = run_ok(&req);
    let (tris_a, bounds_a) = geometry(&core_export(script, scene_mode));
    let (tris_b, bounds_b) = geometry(&textured);
    assert_eq!(tris_a, tris_b, "{name}: triangle count");
    assert_eq!(
        bounds_a.keys().collect::<Vec<_>>(),
        bounds_b.keys().collect::<Vec<_>>(),
        "{name}: parts"
    );
    for (part, a) in &bounds_a {
        let b = &bounds_b[part];
        for k in 0..3 {
            assert!(
                (a.0[k] - b.0[k]).abs() < 1e-6 && (a.1[k] - b.1[k]).abs() < 1e-6,
                "{name}: bounds of {part}: {a:?} vs {b:?}"
            );
        }
    }
}

#[test]
fn box_with_cut() {
    assert_same_geometry(
        "cut",
        r#"a = box(1,1,1) | mat("stone") | cut(cyl(0.2, 2))"#,
        false,
    );
}

#[test]
fn bevelled_box() {
    assert_same_geometry(
        "bevel",
        r#"a = box(1,1,1) | mat("stone") | bevel(all, 0.1)"#,
        false,
    );
}

#[test]
fn subsurf() {
    assert_same_geometry(
        "subsurf",
        r#"a = box(1,1,1) | mat("stone") | subsurf(2)"#,
        false,
    );
}

#[test]
fn two_part_scene() {
    assert_same_geometry(
        "scene",
        r#"a = box(1,1,1) | mat("stone")
b = cyl(0.5, 1, at=(3,0,0)) | mat("stone")"#,
        true,
    );
}
