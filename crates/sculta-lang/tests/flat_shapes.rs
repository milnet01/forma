//! Flat one-sided shapes: card(), poly2d(), and the triangle count that budgets them (FORMA-0017).

use sculta_core::{MeshInvariants, Scene};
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

/// Triangles drawn by a GLB: every node's mesh, as many times as nodes use it.
fn glb_triangles(glb: &[u8]) -> usize {
    let len = u32::from_le_bytes(glb[12..16].try_into().expect("chunk length")) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).expect("glTF JSON");
    let index = |v: &serde_json::Value| v.as_u64().expect("index") as usize;
    doc["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| node["mesh"].is_u64())
        .flat_map(|node| doc["meshes"][index(&node["mesh"])]["primitives"].as_array().expect("primitives"))
        .map(|prim| index(&doc["accessors"][index(&prim["indices"])]["count"]) / 3)
        .sum()
}

#[test]
fn a_card_is_one_face_looking_up_with_the_picture_top_at_plus_y() {
    let (scene, text) = ok("c = card(2, 4, uv=(0.25, 0.5, 0.75, 1))");
    assert!(text.contains("WT=open") && !text.contains("BAD"), "{text}");
    let mesh = scene.get_part("c").expect("part");
    assert_eq!(mesh.faces.len(), 1);
    assert!(mesh.face_normal(0).z > 0.999);
    for (&v, uv) in mesh.faces[0].verts.iter().zip(&mesh.faces[0].uvs) {
        let p = mesh.verts[v];
        // Within a face v grows upwards, so the tile's top, 0.5 down the picture, is v = 0.5.
        let want = [if p.x < 0.0 { 0.25 } else { 0.75 }, if p.y > 0.0 { 0.5 } else { 0.0 }];
        assert_eq!(*uv, want, "at {p:?}");
    }
}

#[test]
fn crossed_cards_join_into_one_standing_mesh() {
    for code in [
        "t = card(1, 2, rot=(90,0,0), z0=0) | add(card(1, 2, rot=(90,0,90), z0=0))",
        "t = card(1, 2, rot=(90,0,0), z0=0) | add([card(1, 2, rot=(90,0,60), z0=0), card(1, 2, rot=(90,0,120), z0=0)])",
        "t = card(1, 2, rot=(90,0,0), z0=0) | radial(3)",
        "t = card(1, 2, at=[(0,0,0), (0.5,0,0.01)], rot=(90,0,0), z0=0)",
    ] {
        let (scene, _) = ok(code);
        let mesh = scene.get_part("t").expect("part");
        assert!(mesh.faces.len() >= 2 && mesh.is_open_surface(), "{code}: {} faces", mesh.faces.len());
        assert!(mesh.faces.iter().all(|f| f.uvs.len() == 4), "{code}: lost UVs");
        let bb = mesh.aabb();
        assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 2.0).abs() < 0.02, "{code}: {bb:?}");
    }
}

#[test]
fn poly2d_fills_the_outline_and_leaves_its_holes_open() {
    let ring = "[(0,0),(4,0),(4,2),(0,2)]";
    let hole = "[(1,0.5),(2,0.5),(2,1.5),(1,1.5)]";
    for (code, area) in [
        (format!("p = poly2d({ring})"), 8.0),
        (format!("p = poly2d({ring}, holes=[{hole}])"), 7.0),
        (format!("p = {ring} | cut2d({hole}) | poly2d()"), 7.0),
        ("p = poly2d([(0,0),(4,0),(4,2),(2,0.5),(0,2)])".into(), 5.0),
    ] {
        let (scene, _) = ok(&code);
        let mesh = scene.get_part("p").expect("part");
        let inv = MeshInvariants::compute(mesh);
        assert!((inv.surface_area - area).abs() < 1e-9, "{code}: area {}", inv.surface_area);
        assert!((0..mesh.faces.len()).all(|f| mesh.face_normal(f).z > 0.999), "{code}: a face looks down");
        for f in &mesh.faces {
            for (&v, uv) in f.verts.iter().zip(&f.uvs) {
                let p = mesh.verts[v];
                let want = [p.x / 4.0, p.y / 2.0];
                assert!((0..2).all(|k| (f64::from(uv[k]) - want[k]).abs() < 1e-6), "{code}: {uv:?} at {p:?}");
            }
        }
    }
    let (scene, _) = ok(&format!("p = {ring} | poly2d(z0=3)"));
    assert!((scene.get_part("p").expect("part").aabb().min.z - 3.0).abs() < 1e-9);
}

#[test]
fn flat_shapes_pass_through_the_ops_that_keep_them_flat_or_bent() {
    for op in [
        "move(1,2,3)", "rot(10,20,30)", "scale(2,1,1)", "mirror(z)", "align_z0(0)", "smooth(60)", "flat()",
        "mat(\"leaf\", double_sided=true)", "color(0,1,0)", "pivot(\"base\")", "group(\"tree\")", "array(3, (2,0,0))",
        "deform(\"bend\", axis=x, angle=40, subdivs=2)", "deform(\"twist\", axis=y, angle=40)",
        "deform(\"curve\", path=[(0,0,0),(0,1,0.2),(0,2,0.8)], axis=y)", "unwrap()",
    ] {
        let (scene, _) = ok(&format!("c = card(1, 2) | {op}"));
        assert!(scene.get_part("c").expect("part").is_open_surface(), "{op}");
    }
    let (scene, _) = ok("_c = card(1, 2)\ni = inst(_c, at=[(0,0,0),(3,0,0)])");
    assert_eq!(scene.total_instance_count(), 2);
}

#[test]
fn a_bent_card_keeps_its_picture_and_its_front() {
    for angle in [60, -60] {
        let (scene, _) = ok(&format!("c = card(1, 2, uv=(0, 0, 0.5, 1)) | deform(\"bend\", axis=y, angle={angle}, subdivs=8)"));
        let mesh = scene.get_part("c").expect("part");
        assert!(mesh.faces.len() > 8);
        assert!((0..mesh.faces.len()).all(|f| mesh.face_normal(f).z > 0.8), "angle {angle}: a face turned over");
        // The arc keeps its length, so v still rises evenly along it.
        let radius = 2.0 / f64::from(angle).to_radians();
        for f in &mesh.faces {
            assert_eq!(f.uvs.len(), 3, "angle {angle}");
            for (&v, uv) in f.verts.iter().zip(&f.uvs) {
                let p = mesh.verts[v];
                let want = [(p.x + 0.5) * 0.5, 0.5 + (p.y / radius).asin() * radius / 2.0];
                assert!((0..2).all(|k| (f64::from(uv[k]) - want[k]).abs() < 1e-5), "angle {angle}: {uv:?} at {p:?}");
            }
        }
    }
}

#[test]
fn thickness_makes_a_card_an_ordinary_solid() {
    let (scene, text) = ok("c = card(2, 2) | solidify(0.2) | cut(cyl(0.3, 2))");
    assert!(text.contains("WT=ok"), "{text}");
    assert!(!scene.get_part("c").expect("part").is_open_surface());
}

#[test]
fn flat_shapes_are_refused_where_a_solid_is_needed() {
    for code in [
        "c = card(2, 2) | add(box(1,1,1))",
        "c = box(1,1,1) | add(card(2, 2))",
        "c = box(1,1,1) | add(card(2, 2, at=(9,9,9)))",
        "c = box(1,1,1) | cut(card(2, 2))",
        "c = card(2, 2) | cut(cyl(0.3, 2))",
        // Lists take a grouped path that drops cutters without volume before cutting.
        "c = box(1,1,1) | cut([card(2,2), card(2,2, at=(0,0,0.2))])",
        "c = box(1,1,1) | cut([card(2,2), cyl(0.2,3)])",
        "c = box(1,1,1) | cut(card(2,2), at=[(0,0,0), (0,0,0.2)])",
        "c = box(1,1,1) | cut(card(2,2, at=(9,9,9)))",
        "c = box(1,1,1) | add([box(1,1,1, at=(3,0,0)), card(2,2)])",
        "c = box(1,1,1) | smooth_cut(card(2,2), 0.1)",
        "c = card(2,2) | smooth_add(card(2,2), 0.1)",
    ] {
        let e = err(code);
        assert!(e.contains("flat, not solid") && e.contains("solidify"), "{code}: {e}");
    }
    let (scene, _) = ok("b = box(1,1,1)\nc = card(2, 2)");
    for ext in ["step", "3mf"] {
        let e = scene.export_scene_bytes(ext).expect_err(ext).to_string();
        assert!(e.contains("c is a flat"), "{ext}: {e}");
    }
    scene.export_scene_bytes("glb").expect("glb");
    let e = err("c = card(1, 1) | extrude(top, 0.5)");
    assert!(e.contains("solidify"), "{e}");
}

#[test]
fn a_mirrored_card_never_lies_on_top_of_itself() {
    let e = err("c = card(1, 2) | mirror(x)");
    assert!(e.contains("crosses x=0"), "{e}");
    for (code, tris) in [
        ("c = card(1, 2, at=(2,0,0)) | mirror(x)", 4),
        ("c = card(1, 2, at=(0.5,0,0)) | mirror(x)", 4),
        // Leaning across the plane gives a crossed pair; lying in it gives a back side.
        ("c = card(1, 2, rot=(0,40,0)) | mirror(x)", 4),
        ("c = card(1, 2) | mirror(z)", 4),
        ("c = card(1, 2) | mirror(x, union=false)", 2),
    ] {
        ok(&format!("{code}\nassert tris(c) == {tris}"));
    }
}

#[test]
fn bad_sizes_and_uv_rectangles_are_refused() {
    for (code, want) in [
        ("c = card(0, 1)", "positive"),
        ("c = card(1, -1)", "positive"),
        ("c = card(1, 1, uv=(0, 0, 0, 1))", "left != right"),
        ("c = card(1, 1, uv=(0, 1))", "uv must be"),
        ("c = poly2d([(0,0),(1,0)])", "poly2d"),
        ("c = poly2d([(0,0),(4,0),(4,2),(0,2)], holes=[[(9,9),(10,9),(10,10)]])", "poly2d hole 0"),
    ] {
        let e = err(code);
        assert!(e.contains(want) && !e.contains("extrude2d"), "{code}: {e}");
    }
}

#[test]
fn tris_counts_what_the_glb_holds() {
    let code = "a = box(1,1,1) | cut(cyl(0.2, 2))\n_leaf = card(1, 2)\nleaves = inst(_leaf, at=[(2,0,0),(4,0,0),(6,0,0)])\n\
                p = poly2d([(0,0),(4,0),(4,2),(2,0.5),(0,2)], at=(0,5,0))";
    let (scene, _) = ok(code);
    let total: usize = scene.triangle_counts().iter().map(|&(_, n)| n).sum();
    assert_eq!(total, glb_triangles(&scene.export_scene_glb_bytes(true).expect("glb")));
    let part = scene.get_part("a").expect("part").triangle_count();
    assert_eq!(part, glb_triangles(&scene.export_part_glb_bytes(Some("a")).expect("glb")));

    ok(&format!("{code}\nassert tris() == {total}\nassert tris(a) == {part}"));
    assert!(err(&format!("{code}\nassert tris() < {total}")).contains("expected"));
    scene.check_triangle_budget(total, true).expect("exactly on budget");
    let e = scene.check_triangle_budget(total - 1, true).expect_err("over").to_string();
    assert!(e.contains(&format!("{total} triangles")) && e.contains(&format!("a {part}")), "{e}");
    // Without --scene only the last part is written, so only it counts.
    scene.check_triangle_budget(3, false).expect("p alone has 3 triangles");
}

#[test]
fn a_card_mapped_onto_a_curved_part_stays_a_card_with_its_picture() {
    let (scene, text) = ok("b = cyl(5, 10, 64)\nc = card(4, 2) | map_surface(b, mode=\"wrap\", offset=0.01)");
    assert!(text.contains("WT=open") && !text.contains("BAD"), "{text}");
    let mesh = scene.get_part("c").expect("part");
    assert!(mesh.faces.len() > 2, "a wide card is divided to follow the curve");
    for f in &mesh.faces {
        assert_eq!(f.uvs.len(), f.verts.len());
        for (&v, uv) in f.verts.iter().zip(&f.uvs) {
            // The card's height runs along the cylinder, and so does the picture's.
            let want = (mesh.verts[v].z + 1.0) / 2.0;
            assert!((f64::from(uv[1]) - want).abs() < 1e-5, "v {} at {:?}", uv[1], mesh.verts[v]);
        }
    }
}
