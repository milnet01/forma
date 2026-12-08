//! INV-2 (maps in their slots, bytes unchanged), INV-3 (MASK over BLEND), INV-10 (tangents).

mod common;

use common::*;
use serde_json::json;

fn all_maps() -> serde_json::Value {
    json!({ "materials": { "stone": {
        "base": "base.png", "normal": "normal.png", "orm": "orm.png", "emissive": "emissive.png"
    }}})
}

#[test]
fn each_map_lands_in_its_slot_with_the_input_bytes() {
    let dir = scratch("maps");
    let (_, glb) = run_ok(&request(
        r#"a = box(1,1,1) | mat("stone")"#,
        all_maps(),
        dir.join("a.glb"),
    ));
    let mats = materials_named(&glb, "stone");
    assert_eq!(mats.len(), 1);
    let m = &glb.json["materials"][mats[0]];
    let file = |n: &str| std::fs::read(fixture(n)).expect("fixture");
    assert_eq!(
        slot_image_bytes(&glb, &m["pbrMetallicRoughness"]["baseColorTexture"]),
        file("base.png")
    );
    assert_eq!(
        slot_image_bytes(&glb, &m["normalTexture"]),
        file("normal.png")
    );
    assert_eq!(
        slot_image_bytes(&glb, &m["occlusionTexture"]),
        file("orm.png")
    );
    assert_eq!(
        slot_image_bytes(&glb, &m["pbrMetallicRoughness"]["metallicRoughnessTexture"]),
        file("orm.png")
    );
    assert_eq!(
        slot_image_bytes(&glb, &m["emissiveTexture"]),
        file("emissive.png")
    );
    assert_eq!(m["emissiveFactor"], json!([1.0, 1.0, 1.0]));
}

#[test]
fn every_same_named_material_gets_the_maps() {
    // Two parts give "stone" different colours, so core writes two materials named "stone".
    let script = r#"a = box(1,1,1) | mat("stone")
b = box(1,1,1, at=(3,0,0)) | mat("stone", color=(1,0,0))"#;
    let mut req = request(script, all_maps(), scratch("dedup").join("a.glb"));
    req.scene = true;
    let (_, glb) = run_ok(&req);
    let mats = materials_named(&glb, "stone");
    assert_eq!(mats.len(), 2, "core should write two 'stone' materials");
    for mi in mats {
        assert!(
            glb.json["materials"][mi]["pbrMetallicRoughness"]["baseColorTexture"].is_object(),
            "material {mi} missed"
        );
    }
}

#[test]
fn mask_replaces_core_blend() {
    let set = json!({ "materials": { "leaf": { "base": "base.png", "alpha": { "mode": "mask", "cutoff": 0.3 } } } });
    let (_, glb) = run_ok(&request(
        r#"a = box(1,1,1) | mat("leaf", alpha=0.5)"#,
        set,
        scratch("mask").join("a.glb"),
    ));
    let m = &glb.json["materials"][materials_named(&glb, "leaf")[0]];
    assert_eq!(m["alphaMode"], "MASK");
    assert!((m["alphaCutoff"].as_f64().expect("cutoff") - 0.3).abs() < 1e-9);
}

#[test]
fn front_face_tangent_points_right_with_bitangent_up() {
    // The model's -Y face is the export frame's +Z face. Box UVs run u along +X and v down
    // the picture, so glTF's bitangent cross(N, T) * w must point up (+Y): w = +1.
    let (_, glb) = run_ok(&request(
        r#"a = box(1,1,1) | mat("stone")"#,
        all_maps(),
        scratch("tangent-sign").join("a.glb"),
    ));
    let mut checked = 0;
    for (_, p) in primitives_of(&glb, materials_named(&glb, "stone")[0]) {
        let nrm = attr(&glb, &p, "NORMAL", 3);
        let tan = attr(&glb, &p, "TANGENT", 4);
        for v in 0..nrm.len() / 3 {
            if nrm[3 * v + 2] > 0.99 {
                let t = &tan[4 * v..4 * v + 4];
                assert!(t[0] > 0.99, "tangent should be +X, got {t:?}");
                assert_eq!(t[3], 1.0, "w should be +1 so the bitangent points up");
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no front-face vertices found");
}

#[test]
fn front_face_uvs_are_spec_v_flipped_once_by_core() {
    // Spec §4.3: the model's -Y face gets u = x, v = z. Core's glTF export writes 1 - v, and
    // the add-on must not flip again. The export frame's y is the model's z.
    let (_, glb) = run_ok(&request(
        r#"a = box(1,1,1) | mat("stone")"#,
        all_maps(),
        scratch("uv-flip").join("a.glb"),
    ));
    let mut checked = 0;
    for (_, p) in primitives_of(&glb, materials_named(&glb, "stone")[0]) {
        let pos = attr(&glb, &p, "POSITION", 3);
        let nrm = attr(&glb, &p, "NORMAL", 3);
        let uv = attr(&glb, &p, "TEXCOORD_0", 2);
        for v in 0..nrm.len() / 3 {
            if nrm[3 * v + 2] > 0.99 {
                let (x, z) = (pos[3 * v], pos[3 * v + 1]);
                assert!(
                    (uv[2 * v] - x).abs() < 1e-5,
                    "u should be x = {x}, got {}",
                    uv[2 * v]
                );
                assert!(
                    (uv[2 * v + 1] - (1.0 - z)).abs() < 1e-5,
                    "v should be 1 - z = {}, got {}",
                    1.0 - z,
                    uv[2 * v + 1]
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no front-face vertices found");
}

#[test]
fn normal_mapped_primitives_carry_unit_orthogonal_tangents() {
    let (_, glb) = run_ok(&request(
        r#"a = box(1,1,1) | mat("stone")"#,
        all_maps(),
        scratch("tangents").join("a.glb"),
    ));
    let prims = primitives_of(&glb, materials_named(&glb, "stone")[0]);
    assert!(!prims.is_empty());
    for (_, p) in prims {
        let pos = attr(&glb, &p, "POSITION", 3);
        let nrm = attr(&glb, &p, "NORMAL", 3);
        let tan = attr(&glb, &p, "TANGENT", 4);
        assert_eq!(tan.len() / 4, pos.len() / 3, "one tangent per vertex");
        for v in 0..pos.len() / 3 {
            let t = &tan[4 * v..4 * v + 4];
            let n = &nrm[3 * v..3 * v + 3];
            let len = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
            let along = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
            assert!((len - 1.0).abs() < 1e-3, "vertex {v}: |t| = {len}");
            assert!(along.abs() < 1e-3, "vertex {v}: t·n = {along}");
            assert!(t[3] == 1.0 || t[3] == -1.0, "vertex {v}: w = {}", t[3]);
        }
    }
}
