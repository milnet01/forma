//! normals() on flat shapes: the lighting directions of foliage cards (FORMA-0053).

use sculta_core::{math::Vec3, PolyMesh, Scene};
use sculta_lang::{eval_script, Dialect};

fn eval(code: &str) -> Result<(Scene, String), String> {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    let obs = eval_script(&mut scene, Dialect::Pipe, code)?;
    if obs.ok {
        Ok((scene, obs.text))
    } else {
        Err(obs.text)
    }
}

fn ok(code: &str) -> (Scene, String) {
    eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn err(code: &str) -> String {
    eval(code).err().unwrap_or_else(|| panic!("{code}: accepted"))
}

/// Every face corner of a mesh with the normal it is shaded with.
fn corners(mesh: &PolyMesh) -> Vec<(Vec3, Vec3)> {
    let normals = mesh.compute_corner_normals();
    mesh.faces
        .iter()
        .zip(&normals)
        .flat_map(|(f, ns)| f.verts.iter().zip(ns).map(|(&v, &n)| (mesh.verts[v], n)))
        .collect()
}

fn assert_normals(code: &str, want: impl Fn(Vec3) -> Vec3) -> String {
    let (scene, text) = ok(code);
    let mesh = scene.get_part("c").expect("part");
    let all = corners(mesh);
    assert!(all.len() >= 4, "{code}");
    for (p, n) in all {
        let w = want(p).normalized();
        assert!((n - w).len() < 1e-6, "{code}: {n:?} at {p:?}, want {w:?}");
    }
    text
}

/// World position and normal of every vertex a GLB draws, in Sculta's Z-up axes.
fn glb_vertices(glb: &[u8]) -> Vec<(Vec3, Vec3)> {
    let len = u32::from_le_bytes(glb[12..16].try_into().expect("chunk length")) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).expect("glTF JSON");
    let bin = &glb[20 + len + 8..];
    let index = |v: &serde_json::Value| v.as_u64().unwrap_or(0) as usize;
    let vec3s = |acc: &serde_json::Value| -> Vec<Vec3> {
        let acc = &doc["accessors"][index(acc)];
        assert_eq!(acc["componentType"], 5126, "float vertices");
        let view = &doc["bufferViews"][index(&acc["bufferView"])];
        let start = index(&view["byteOffset"]) + index(&acc["byteOffset"]);
        let stride = view["byteStride"].as_u64().unwrap_or(12) as usize;
        let num = |at: usize| f64::from(f32::from_le_bytes(bin[at..at + 4].try_into().expect("f32")));
        (0..index(&acc["count"]))
            .map(|i| start + i * stride)
            .map(|at| Vec3::new(num(at), num(at + 4), num(at + 8)))
            .collect()
    };
    let zup = |v: Vec3| Vec3::new(v.x, -v.z, v.y);
    let mut out = Vec::new();
    for node in doc["nodes"].as_array().expect("nodes").iter().filter(|n| n["mesh"].is_u64()) {
        assert!(node["matrix"].is_null() && node["scale"].is_null(), "{node}");
        let part = |key: &str, i: usize, or: f64| node[key][i].as_f64().unwrap_or(or);
        let t = Vec3::new(part("translation", 0, 0.0), part("translation", 1, 0.0), part("translation", 2, 0.0));
        let q = Vec3::new(part("rotation", 0, 0.0), part("rotation", 1, 0.0), part("rotation", 2, 0.0));
        let w = part("rotation", 3, 1.0);
        let turn = |v: Vec3| v + (q.cross(v) * w + q.cross(q.cross(v))) * 2.0;
        for prim in doc["meshes"][index(&node["mesh"])]["primitives"].as_array().expect("primitives") {
            let attrs = &prim["attributes"];
            for (p, n) in vec3s(&attrs["POSITION"]).into_iter().zip(vec3s(&attrs["NORMAL"])) {
                out.push((zup(turn(p) + t), zup(turn(n))));
            }
        }
    }
    out
}

const TUFT: &str = "card(1, 2, rot=(90,0,0), z0=0) | add(card(1, 2, rot=(90,0,90), z0=0))";

#[test]
fn up_points_every_corner_at_the_sky() {
    assert_normals(&format!("c = {TUFT} | normals(\"up\")"), |_| Vec3::Z);
    assert_normals(&format!("c = normals({TUFT}, mode=\"up\")"), |_| Vec3::Z);
    // smooth() and flat() before it do not matter.
    assert_normals("c = card(1, 2, rot=(90,0,0)) | flat() | normals(\"up\")", |_| Vec3::Z);
}

#[test]
fn out_points_away_from_the_centre() {
    // The default centre is the middle of the shape's bounding box, here (0, 0, 1).
    assert_normals(&format!("c = {TUFT} | normals(\"out\")"), |p| p - Vec3::new(0.0, 0.0, 1.0));
    assert_normals(&format!("c = {TUFT} | normals(\"out\", at=(0,0,-1))"), |p| p - Vec3::new(0.0, 0.0, -1.0));
    // A corner exactly on the centre has no outward direction, so it looks up.
    assert_normals("c = card(2, 2) | normals(\"out\", at=(1,1,0))", |p| {
        let d = p - Vec3::new(1.0, 1.0, 0.0);
        if d.len() < 1e-9 { Vec3::Z } else { d }
    });
}

#[test]
fn moves_and_copies_carry_the_normals_with_the_shape() {
    for op in ["move(1,2,3)", "align_z0(4)", "mat(\"leaf\", double_sided=true)", "color(0,1,0)", "pivot(\"base\")",
        "rot(0,0,35)", "radial(3)", "array(3, (4,0,0))", "scale(2)", "unwrap()", "group(\"tree\")",
        "add(card(1, 2, at=(5,0,0)) | normals(\"up\"))", "vcolor(color=(1,0,0))"] {
        let text = assert_normals(&format!("c = {TUFT} | normals(\"up\") | {op}"), |_| Vec3::Z);
        assert!(!text.contains("dropped"), "{op}: {text}");
    }
    assert_normals(&format!("c = {TUFT} | normals(\"up\") | rot(90,0,0)"), |_| Vec3::new(0.0, -1.0, 0.0));
    assert_normals("c = card(1, 2, at=(3,0,0)) | normals(\"out\", at=(2,0,-1)) | mirror(x)", |p| {
        p - Vec3::new(2.0 * p.x.signum(), 0.0, -1.0)
    });
    // Stretching a sphere of normals keeps them square to the stretched sphere.
    assert_normals(&format!("c = {TUFT} | normals(\"out\", at=(0,0,0)) | scale(2,1,1)"), |p| {
        Vec3::new(p.x / 4.0, p.y, p.z)
    });
}

#[test]
fn joined_cards_keep_their_own_normals() {
    let (scene, _) = ok("c = card(1, 1) | normals(\"out\") | add(card(1, 1, rot=(90,0,0), at=(5,0,0)))");
    let all = corners(scene.get_part("c").expect("part"));
    assert_eq!(all.len(), 8);
    for (p, n) in all {
        let want = if p.x < 2.0 { p.normalized() } else { Vec3::new(0.0, -1.0, 0.0) };
        assert!((n - want).len() < 1e-6, "{n:?} at {p:?}");
    }
}

#[test]
fn ops_that_rebuild_the_faces_drop_the_normals_and_say_so() {
    for op in ["deform(\"bend\", axis=y, angle=40, subdivs=4)", "smooth(60)", "flat()", "solidify(0.1)"] {
        let (scene, text) = ok(&format!("c = card(1, 2) | normals(\"out\") | {op}"));
        assert!(!scene.get_part("c").expect("part").has_custom_normals(), "{op}");
        assert!(text.contains("dropped the normals()"), "{op}: {text}");
    }
    // Set again after the bend, they hold.
    let text = assert_normals("c = card(1, 2) | deform(\"bend\", axis=y, angle=40, subdivs=4) | normals(\"up\")", |_| Vec3::Z);
    assert!(!text.contains("dropped"), "{text}");
}

#[test]
fn the_glb_holds_the_chosen_normals() {
    // Two turned copies: a shared mesh must not turn one copy's normals into the other's.
    let code = "_t = card(1, 2, rot=(90,0,0), z0=0)\n\
                a = _t | normals(\"out\", at=(0,0,-1))\n\
                b = _t | rot(0,0,50) | move(6,0,0) | normals(\"out\", at=(6,0,-1))\n\
                d = _t | rot(0,70,0) | move(12,0,0) | normals(\"up\")\n\
                e = _t | move(18,0,0) | normals(\"up\")\n\
                g = _t | move(24,0,0)";
    let (scene, _) = ok(code);
    let all = glb_vertices(&scene.export_scene_glb_bytes(true).expect("glb"));
    assert_eq!(all.len(), 20);
    for (p, n) in all {
        let want = match (p.x / 6.0).round() as i32 {
            0 => p - Vec3::new(0.0, 0.0, -1.0),
            1 => p - Vec3::new(6.0, 0.0, -1.0),
            2 | 3 => Vec3::Z,
            _ => Vec3::new(0.0, -1.0, 0.0),
        };
        assert!((n - want.normalized()).len() < 1e-4, "{n:?} at {p:?}");
    }
    let glb = scene.export_part_glb_bytes(Some("e")).expect("glb");
    assert!(glb_vertices(&glb).iter().all(|(_, n)| (*n - Vec3::Z).len() < 1e-6));
}

/// An attribute of every vertex in a one-part GLB, `N` floats each.
fn glb_attribute<const N: usize>(glb: &[u8], name: &str) -> Vec<[f32; N]> {
    let len = u32::from_le_bytes(glb[12..16].try_into().expect("chunk length")) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).expect("glTF JSON");
    let index = |v: &serde_json::Value| v.as_u64().unwrap_or(0) as usize;
    let acc = &doc["accessors"][index(&doc["meshes"][0]["primitives"][0]["attributes"][name])];
    assert_eq!((&acc["type"], &acc["componentType"]), (&format!("VEC{N}").into(), &5126.into()));
    let view = &doc["bufferViews"][index(&acc["bufferView"])];
    let start = 20 + len + 8 + index(&view["byteOffset"]) + index(&acc["byteOffset"]);
    let stride = view["byteStride"].as_u64().unwrap_or(4 * N as u64) as usize;
    (0..index(&acc["count"]))
        .map(|i| start + i * stride)
        .map(|at| std::array::from_fn(|k| f32::from_le_bytes(glb[at + 4 * k..at + 4 * k + 4].try_into().expect("f32"))))
        .collect()
}

/// The TANGENT.w of every vertex in a one-part GLB.
fn tangent_signs(glb: &[u8]) -> Vec<f32> {
    glb_attribute::<4>(glb, "TANGENT").iter().map(|t| t[3]).collect()
}

#[test]
fn copies_take_the_smoothing_of_the_scene() {
    let vertices = |code: &str, smooth_deg: Option<f64>| {
        let (mut scene, _) = ok(code);
        scene.export_settings.smooth_deg = smooth_deg;
        glb_attribute::<3>(&scene.export_scene_glb_bytes(true).expect("glb"), "NORMAL").len()
    };
    let (part, copies) = ("p = cyl(1, 1)", "_c = cyl(1, 1)\ni = inst(_c, at=[(0,0,0),(3,0,0)])");
    assert_eq!(vertices(part, None), vertices(copies, None));
    // Flat faces share no vertices, so there are more of them.
    assert!(vertices(part, Some(0.0)) > vertices(part, None));
    assert_eq!(vertices(part, Some(0.0)), vertices(copies, Some(0.0)));
}

#[test]
fn a_card_shows_its_picture_the_right_way_up_in_a_file() {
    let (scene, _) = ok("c = card(1, 2)");
    let glb = scene.export_part_glb_bytes(Some("c")).expect("glb");
    // glTF: the card's +Y is -Z, and v = 0 is the picture's top row.
    for (p, uv) in glb_attribute::<3>(&glb, "POSITION").iter().zip(glb_attribute::<2>(&glb, "TEXCOORD_0")) {
        let want = [if p[0] < 0.0 { 0.0 } else { 1.0 }, if p[2] < 0.0 { 0.0 } else { 1.0 }];
        assert_eq!(uv, want, "at {p:?}");
    }
    // The picture is not mirrored, so a bump points up: cross(N, T) * w runs up the picture.
    assert_eq!(tangent_signs(&glb), [1.0; 4]);

    // OBJ: v = 1 is the top row.
    let obj = sculta_core::export::write_obj_bytes(scene.get_part("c").expect("part")).expect("obj");
    let obj = String::from_utf8(obj).expect("text");
    let rows = |key: &str| {
        let lines = obj.lines().filter_map(|l| l.strip_prefix(key));
        lines.map(|l| l.split_whitespace().nth(1).expect("y").parse::<f64>().expect("number")).collect::<Vec<_>>()
    };
    let (heights, tops) = (rows("v "), rows("vt "));
    assert_eq!(heights.len(), tops.len());
    for (y, v) in heights.iter().zip(&tops) {
        assert_eq!(*v, if *y > 0.0 { 1.0 } else { 0.0 }, "{obj}");
    }
}

#[test]
fn a_normal_map_keeps_one_handedness_across_a_card() {
    let signs = |op: &str| {
        let (scene, _) = ok(&format!("c = card(1, 2, rot=(90,0,20), z0=0){op}"));
        tangent_signs(&scene.export_part_glb_bytes(Some("c")).expect("glb"))
    };
    let plain = signs("");
    assert!(plain.len() == 4 && plain.iter().all(|w| *w == plain[0]), "{plain:?}");
    for op in [" | normals(\"up\")", " | normals(\"out\")", " | normals(\"out\", at=(0,-0.1,1))"] {
        assert_eq!(signs(op), plain, "{op}");
    }
}

#[test]
fn the_compact_dialect_says_when_it_drops_them() {
    for op in ["subdiv c 1", "ins c all 0.1"] {
        let (mut scene, _) = ok("c = card(1, 2) | normals(\"up\")");
        // Strict mode refuses these ops on a flat shape before their result is kept.
        scene.strict_manifold = false;
        let obs = eval_script(&mut scene, Dialect::Compact, op).expect(op);
        assert!(obs.text.contains("dropped the normals()"), "{op}: {}", obs.text);
        assert!(!scene.get_part("c").expect("part").has_custom_normals(), "{op}");
    }
}

#[test]
fn a_bare_flat_leaves_them_alone() {
    let (scene, _) = ok(&format!("flat()\nc = {TUFT} | normals(\"up\")"));
    let glb = scene.export_part_glb_bytes(Some("c")).expect("glb");
    assert!(glb_vertices(&glb).iter().all(|(_, n)| (*n - Vec3::Z).len() < 1e-6));
}

#[test]
fn placed_copies_turn_and_stretch_the_normals() {
    let (scene, _) = ok("_t = card(1, 2) | normals(\"out\", at=(0,0,-1))\ni = inst(_t, at=[(0,0,0)], rot=[(0,90,0)], scale=[(2,1,1)])");
    let node = scene.placed_nodes().next().expect("copy");
    let mesh = node.world_mesh();
    for (p, n) in corners(&mesh) {
        // Local (x, y, 0) is stretched to (2x, y, 0), then turned to (0, y, -2x).
        let local = Vec3::new(-p.z / 2.0, p.y, 0.0) - Vec3::new(0.0, 0.0, -1.0);
        let want = Vec3::new(local.z, local.y, -local.x / 2.0).normalized();
        assert!((n - want).len() < 1e-6, "{n:?} at {p:?}, want {want:?}");
    }
}

#[test]
fn wrong_uses_are_refused() {
    for (code, want) in [
        ("c = box(1,1,1) | normals(\"up\")", "card() or poly2d()"),
        ("c = card(1, 1) | normals()", "missing mode"),
        ("c = card(1, 1) | normals(\"down\")", "unknown normals mode 'down'"),
        ("c = card(1, 1) | normals(\"up\", at=(0,0,0))", "at= applies only to"),
        ("c = card(1, 1) | normals(\"out\", (0,0,0), 3)", "positional"),
    ] {
        let e = err(code);
        assert!(e.contains(want), "{code}: {e}");
    }
}
