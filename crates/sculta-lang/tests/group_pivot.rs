use sculta_core::{import::read_glb_parts, instancing::GlbSceneOptions, Scene};
use sculta_lang::{eval_script, Dialect};
use serde_json::{json, Value};

fn scene(code: &str) -> Scene {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, code).expect("valid group script");
    s
}

fn gltf(bytes: &[u8]) -> Value {
    let len = u32::from_le_bytes(bytes[12..16].try_into().expect("chunk length"));
    serde_json::from_slice(&bytes[20..20 + len as usize]).expect("glTF JSON")
}

fn node<'a>(doc: &'a Value, name: &str) -> &'a Value {
    doc["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|n| n["name"] == name)
        .expect("named node")
}

#[test]
fn nested_pivots_include_later_descendants_and_keep_part_origins() {
    let s = scene(
        r#"
        units("mm")
        foot = box(2000,2000,2000,at=(1000,2000,3000)) | pivot("base") | group(" rig /",pivot="base")
        top = box(2000,2000,2000,at=(-5000,4000,7000)) | mirror("x", union=false) | pivot("center")
        group("rig/arm/head", ["top"], pivot=(4000,3000,6000))
        far = box(1,1,1,at=(90000,0,0)) | group("rig2")
    "#,
    );
    // World bounds [0,1,2]..[6,5,8] m. Child translations are local, in (x,z,-y).
    let doc = gltf(&s.export_scene_glb_bytes(true).unwrap());
    assert_eq!(node(&doc, "rig")["translation"], json!([3.0, 2.0, -3.0]));
    assert_eq!(node(&doc, "foot")["translation"], json!([-2.0, 0.0, 1.0]));
    assert_eq!(node(&doc, "arm")["translation"], json!([-3.0, -2.0, 3.0]));
    assert_eq!(node(&doc, "head")["translation"], json!([4.0, 6.0, -3.0]));
    assert_eq!(node(&doc, "top")["translation"], json!([1.0, 1.0, -1.0]));
    let z = gltf(&s.export_scene_glb_bytes(false).unwrap());
    assert_eq!(node(&z, "rig")["translation"], json!([3.0, 3.0, 2.0]));
}

#[test]
fn group_center_preserves_shared_mesh_placements() {
    let s = scene(
        r#"
        a = box(2,2,2,at=(4,1,3)) | group("pair",pivot="center")
        b = box(2,2,2,at=(8,1,3)) | group("pair")
    "#,
    );
    let bytes = s.export_scene_glb_bytes(true).unwrap();
    let doc = gltf(&bytes);
    assert_eq!(node(&doc, "pair")["translation"], json!([6.0, 3.0, -1.0]));
    assert_eq!(doc["meshes"].as_array().unwrap().len(), 1);
    for (name, mesh) in read_glb_parts(&bytes, None).unwrap() {
        assert_eq!(mesh.aabb().center().x, if name == "a" { 4.0 } else { 8.0 });
    }
}

#[test]
fn transformed_instances_rotate_about_the_group_in_both_profiles() {
    let s = scene(
        r#"
        _box = box(1,2,3,at=(1,0,0))
        inst(_box, at=[(4*i,1,3) for i in range(64)], rot=(0,0,90), scale=(2,1,1), name="row")
        group("bank", "row", pivot="center")
    "#,
    );
    for opts in [GlbSceneOptions::default(), GlbSceneOptions::realtime()] {
        let bytes = s.export_scene_glb_bytes_with_options(opts).unwrap();
        let doc = gltf(&bytes);
        assert_eq!(node(&doc, "bank")["translation"], json!([126.0, 3.0, -3.0]));
        if opts.gpu_instancing {
            assert_eq!(
                doc["extensionsRequired"],
                json!(["EXT_mesh_gpu_instancing"])
            );
        } else {
            assert_eq!(
                node(&doc, "row_0")["translation"],
                json!([-126.0, 0.0, 2.0])
            );
        }
        let mut parts = read_glb_parts(&bytes, None).unwrap();
        parts.sort_by(|a, b| a.1.aabb().min.x.total_cmp(&b.1.aabb().min.x));
        assert_eq!(parts.len(), 64);
        for (i, (_, mesh)) in parts.iter().enumerate() {
            let c = mesh.aabb().center();
            assert!(
                (c.x - 4.0 * i as f64).abs() < 1e-5
                    && (c.y - 3.0).abs() < 1e-5
                    && (c.z - 3.0).abs() < 1e-5
            );
        }
    }
}

#[test]
fn origin_is_compatible_and_invalid_edits_roll_back() {
    let mut s = scene(r#"a = box(1,2,3,at=(5,0,1)) | group("g")"#);
    let before = s.export_scene_glb_bytes(true).unwrap();
    eval_script(
        &mut s,
        Dialect::Pipe,
        r#"group("g", ["a"], pivot="origin")"#,
    )
    .unwrap();
    assert_eq!(before, s.export_scene_glb_bytes(true).unwrap());
    for code in [
        r#"group("g", ["a"], pivot="side")"#,
        r#"group("g", ["a"], "base")"#,
        r#"group("g", ["a"], pivot=(1e80,0,0))"#,
        r#"a = box(1,1,1) | group("g", pivot=(1,2))"#,
        r#"group("/", "a", pivot="center")"#,
        "group(\"g\", \"a\", pivot=\"center\")\ndel(\"missing\")",
    ] {
        assert!(eval_script(&mut s, Dialect::Pipe, code).is_err(), "{code}");
        assert_eq!(before, s.export_scene_glb_bytes(true).unwrap());
    }
}

#[test]
fn mapping_world_vertices_preserves_group_pivot_settings() {
    let s = scene(r#"a = box(2,2,2,at=(4,5,6)) | group("rig", pivot="base")"#);
    let mapped = s.map_world_vertices(|v| v * 2.0);
    let doc = gltf(&mapped.export_scene_glb_bytes(true).unwrap());
    assert_eq!(node(&doc, "rig")["translation"], json!([8.0, 10.0, -10.0]));
}
