//! Report each dropped texture feature once, and only for materials used by the import.
use sculta_core::import::GlbImportWarnings;
use sculta_core::Scene;
use serde_json::{json, Value};

fn glb_with_json(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json_bytes = serde_json::to_vec(doc).expect("test doc serializes");
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((12 + 8 + json_bytes.len() + 8 + bin.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(bin);
    out
}

fn warning(scene: &Scene, name: &str) -> Option<String> {
    let mut warnings = GlbImportWarnings::default();
    scene
        .load_asset_mesh_with_warnings(name, None, &mut warnings)
        .expect("load GLB");
    warnings.message()
}

#[test]
fn scene_warning_reports_dropped_features_for_assets() {
    // A plain exported box GLB carries no textures: silent.
    let mut s = Scene::new();
    s.add_box("b", 1.0, 1.0, 1.0, sculta_core::math::Vec3::ZERO)
        .expect("box fixture");
    let glb = s
        .export_mesh_bytes(s.get_part("b").expect("box fixture"), "glb")
        .expect("box fixture");
    s.insert_asset("plain.glb", glb.clone());
    assert_eq!(warning(&s, "plain.glb"), None);

    // Only primitives that reference the material should trigger its warnings.
    let json_len = u32::from_le_bytes(glb[12..16].try_into().expect("box fixture")) as usize;
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + json_len]).expect("box fixture");
    let bin_off = 20 + json_len;
    let bin_len =
        u32::from_le_bytes(glb[bin_off..bin_off + 4].try_into().expect("box fixture")) as usize;
    let bin = &glb[bin_off + 8..bin_off + 8 + bin_len];
    doc["materials"] = json!([{
        "pbrMetallicRoughness": {
            "baseColorTexture": {"index": 0, "texCoord": 1},
            "metallicRoughnessTexture": {"index": 0}
        },
        "normalTexture": {"index": 0},
        "occlusionTexture": {"index": 0}
    }]);
    let prim = &mut doc["meshes"][0]["primitives"][0];
    prim.as_object_mut().expect("primitive").remove("material");
    s.insert_asset("unused.glb", glb_with_json(&doc, bin));
    assert_eq!(warning(&s, "unused.glb"), None);

    let prim = &mut doc["meshes"][0]["primitives"][0];
    prim["material"] = json!(0);
    prim["attributes"]["TEXCOORD_1"] = json!(0);
    let copy = prim.clone();
    doc["meshes"][0]["primitives"]
        .as_array_mut()
        .expect("primitives")
        .push(copy);
    s.insert_asset("dropped.glb", glb_with_json(&doc, bin));
    assert_eq!(
        warning(&s, "dropped.glb").as_deref(),
        Some("GLB features not kept on import: normal maps, occlusion maps, metallic-roughness maps, textures sampled from TEXCOORD_1+, extra UV sets TEXCOORD_1+")
    );
}

#[test]
fn import_scene_places_foreign_cameras_and_lights() {
    let mut s = Scene::new();
    s.unit = sculta_core::Unit::Meter;
    s.add_box("b", 1.0, 1.0, 1.0, sculta_core::math::Vec3::ZERO).expect("box fixture");
    let glb = s.export_mesh_bytes(s.get_part("b").expect("box fixture"), "glb").expect("box fixture");
    let json_len = u32::from_le_bytes(glb[12..16].try_into().expect("length")) as usize;
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + json_len]).expect("document");
    let bin = &glb[28 + json_len..];
    // A parent turned a quarter about Y (glTF's up), doubled and moved holds all three.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let first = doc["nodes"].as_array().expect("nodes").len();
    doc["cameras"] = json!([
        {"type": "perspective", "name": "lens", "perspective": {"yfov": 1.0, "znear": 0.1}},
        {"type": "orthographic", "orthographic": {"xmag": 1, "ymag": 1, "znear": 0.1, "zfar": 9}}
    ]);
    doc["extensions"]["KHR_lights_punctual"] = json!({"lights": [{"type": "spot", "range": 5}]});
    let nodes = doc["nodes"].as_array_mut().expect("nodes");
    nodes.extend([
        json!({"translation": [1, 2, 3], "rotation": [0, half, 0, half], "scale": [2, 2, 2],
               "children": [first + 1, first + 2, first + 3]}),
        json!({"camera": 0, "translation": [0, 0, 1]}),
        // The camera cannot be kept, its light can; a light that is not defined adds nothing.
        json!({"camera": 1, "extensions": {"KHR_lights_punctual": {"light": 0}}}),
        json!({"extensions": {"KHR_lights_punctual": {"light": 99}}}),
    ]);
    doc["scenes"][0]["nodes"].as_array_mut().expect("roots").push(json!(first));

    let mut into = Scene::new();
    into.unit = sculta_core::Unit::Meter;
    into.insert_asset("rig.glb", glb_with_json(&doc, bin));
    let mut warnings = GlbImportWarnings::default();
    into.import_glb_scene_with_warnings("rig.glb", None, false, &mut warnings).expect("import");
    assert_eq!(
        warnings.message().as_deref(),
        Some("GLB features not kept on import: cameras without perspective, light ranges")
    );
    let near = |a: sculta_core::math::Vec3, b: [f64; 3]| {
        (a - sculta_core::math::Vec3::new(b[0], b[1], b[2])).len_sq() < 1e-18
    };
    // glTF (x, y, z) is Sculta (x, -z, y); the quarter turn takes +Z to +X.
    let cam = &into.cameras()[0];
    assert_eq!((into.cameras().len(), cam.name.as_str()), (1, "lens"));
    assert!(near(cam.eye, [3.0, -3.0, 2.0]) && near(cam.target, [2.0, -3.0, 2.0]), "{cam:?}");
    assert!(near(cam.up, [0.0, 0.0, 1.0]) && cam.zfar.is_none(), "{cam:?}");
    let light = &into.lights()[0];
    assert_eq!((into.lights().len(), light.name.as_str(), light.color), (1, "loaded_spot_0", [1.0; 3]));
    assert!(near(light.pos, [1.0, -3.0, 2.0]) && (light.outer_cone_deg - 45.0).abs() < 1e-9, "{light:?}");
}

#[test]
fn names_shared_by_many_nodes_are_charged_to_the_import_budget() {
    let mut s = Scene::new();
    s.add_box("b", 1.0, 1.0, 1.0, sculta_core::math::Vec3::ZERO).expect("box fixture");
    let glb = s.export_mesh_bytes(s.get_part("b").expect("box fixture"), "glb").expect("box fixture");
    let json_len = u32::from_le_bytes(glb[12..16].try_into().expect("length")) as usize;
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + json_len]).expect("document");
    let bin = &glb[28 + json_len..];
    doc["extensions"]["KHR_lights_punctual"] =
        json!({"lights": [{"type": "point", "name": "x".repeat(1 << 20)}]});
    let first = doc["nodes"].as_array().expect("nodes").len();
    for i in 0..40 {
        doc["nodes"].as_array_mut().expect("nodes").push(json!({"extensions": {"KHR_lights_punctual": {"light": 0}}}));
        doc["scenes"][0]["nodes"].as_array_mut().expect("roots").push(json!(first + i));
    }
    let mut into = Scene::new();
    into.insert_asset("many.glb", glb_with_json(&doc, bin));
    let err = into.import_glb_scene("many.glb", None, false).expect_err("40 MB of names").to_string();
    assert!(err.contains("names exceed the import size budget"), "{err}");
}
