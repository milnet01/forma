use sculta_core::export::write_glb_bytes;
use sculta_core::{MeshInvariants, Scene};
use sculta_lang::{eval_script, Dialect};

fn parse_glb_chunks(glb: &[u8]) -> (serde_json::Value, &[u8]) {
    assert!(
        glb.len() >= 28 && &glb[0..4] == b"glTF",
        "invalid GLB header"
    );
    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    assert_eq!(&glb[16..20], b"JSON");
    let json_end = 20 + json_len;
    let root: serde_json::Value =
        serde_json::from_slice(&glb[20..json_end]).expect("valid glTF JSON chunk");
    let bin_len = u32::from_le_bytes([
        glb[json_end],
        glb[json_end + 1],
        glb[json_end + 2],
        glb[json_end + 3],
    ]) as usize;
    assert_eq!(&glb[json_end + 4..json_end + 8], b"BIN\0");
    let bin_start = json_end + 8;
    (root, &glb[bin_start..bin_start + bin_len])
}

fn read_accessor_f32<const N: usize>(
    root: &serde_json::Value,
    bin: &[u8],
    acc_idx: usize,
) -> Vec<[f32; N]> {
    let acc = &root["accessors"][acc_idx];
    assert_eq!(acc["componentType"].as_u64(), Some(5126));
    let count = acc["count"].as_u64().expect("accessor count") as usize;
    let bv_idx = acc["bufferView"].as_u64().expect("bufferView idx") as usize;
    let bv = &root["bufferViews"][bv_idx];
    let offset = bv["byteOffset"].as_u64().unwrap_or(0) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let base = offset + i * N * 4;
        let mut arr = [0.0f32; N];
        for (c, slot) in arr.iter_mut().enumerate() {
            let b = base + c * 4;
            *slot = f32::from_le_bytes([bin[b], bin[b + 1], bin[b + 2], bin[b + 3]]);
        }
        out.push(arr);
    }
    out
}

#[test]
fn test_multi_segment_boolean_seam_convex_and_concave_fillets() {
    let mut scene = Scene::new();
    scene.strict_manifold = true;

    let script = r#"
        # 1. Batched multi-hole cut + 3-segment boolean seam fillet
        flange_s1 = box(40, 24, 6)
          | cut(cyl(3.5, 14, segs=24), at=[(-10, 0, 0), (10, 0, 0)])
          | bevel(seam, 0.8, segs=1)

        flange_s3 = box(40, 24, 6)
          | cut(cyl(3.5, 14, segs=24), at=[(-10, 0, 0), (10, 0, 0)])
          | bevel(seam, 0.8, segs=3)

        # 2. Concave boss-on-plate union seam fillet
        boss_s1 = box(30, 30, 6, z0=0)
          | add(cyl(6, 12, segs=28, z0=5))
          | bevel(seam, 1.4, segs=1)

        boss_s4 = box(30, 30, 6, z0=0)
          | add(cyl(6, 12, segs=28, z0=5))
          | bevel(seam, 1.4, segs=4)

        # 3. Sloped lofted hood wing with multi-seg general fillet
        wing = loft([
          (0, [(0, -12), (5, -12), (5, 18), (0, 18)]),
          (14, [(-1.5, -6), (2.5, -6), (2.5, 18), (-1.5, 18)]),
          (30, [(-2.5, 2), (1.0, 2), (1.0, 16), (-2.5, 16)])
        ], segs=12)
          | bevel("sharp:28", 0.45, segs=3)
    "#;

    let obs = eval_script(&mut scene, Dialect::Pipe, script).expect("eval multi-seg seam fillets");
    assert!(obs.ok, "{}", obs.text);

    for name in ["flange_s1", "flange_s3", "boss_s1", "boss_s4", "wing"] {
        let m = scene.get_part(name).expect(name);
        let inv = MeshInvariants::compute(m);
        assert!(inv.is_valid_solid(), "{name} invalid solid: {inv:?}");
    }

    // Convex hole rim fillet (s3) retains more solid volume than flat chamfer (s1)
    let v_flange_1 = MeshInvariants::compute(scene.get_part("flange_s1").unwrap()).volume;
    let v_flange_3 = MeshInvariants::compute(scene.get_part("flange_s3").unwrap()).volume;
    assert!(
        v_flange_3 > v_flange_1,
        "convex 3-seg hole seam fillet should retain more volume than 1-seg chamfer ({v_flange_3} vs {v_flange_1})"
    );

    // Concave boss base fillet (s4) curves inward into the valley (less added wedge volume than flat 45-deg chamfer s1)
    let v_boss_1 = MeshInvariants::compute(scene.get_part("boss_s1").unwrap()).volume;
    let v_boss_4 = MeshInvariants::compute(scene.get_part("boss_s4").unwrap()).volume;
    assert!(
        v_boss_4 < v_boss_1,
        "concave 4-seg boss seam fillet should curve inward vs flat chamfer wedge ({v_boss_4} vs {v_boss_1})"
    );
}

#[test]
fn test_mikktspace_and_radial_spun_metal_gltf_tangents() {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        units("mm")
        plain = box(10, 10, 10)
        unwrapped = box(20, 14, 8) | bevel(vertical, 2, segs=3) | unwrap()
        button = revolve([(0, 0), (8, 0), (8, 4), (7.5, 4.5), (0, 4.5)], segs=48)
          | move(-8.8, -22.5, 26.5)
          | tangents("radial")
        "#,
    )
    .expect("eval tangent parts");

    // 1. Plain untextured mesh omits TEXCOORD_0 and TANGENT
    let plain_glb = write_glb_bytes(scene.get_part("plain").unwrap(), true).unwrap();
    let (pjson, _) = parse_glb_chunks(&plain_glb);
    let pattrs = &pjson["meshes"][0]["primitives"][0]["attributes"];
    assert!(pattrs.get("TEXCOORD_0").is_none());
    assert!(pattrs.get("TANGENT").is_none());

    // 2. Unwrapped mesh emits unit orthogonal MikkTSpace TANGENTs
    let u_glb = write_glb_bytes(scene.get_part("unwrapped").unwrap(), true).unwrap();
    let (ujson, ubin) = parse_glb_chunks(&u_glb);
    let uattrs = &ujson["meshes"][0]["primitives"][0]["attributes"];
    let nrms = read_accessor_f32::<3>(&ujson, ubin, uattrs["NORMAL"].as_u64().unwrap() as usize);
    let tans = read_accessor_f32::<4>(&ujson, ubin, uattrs["TANGENT"].as_u64().unwrap() as usize);
    assert_eq!(nrms.len(), tans.len());
    for (n, t) in nrms.iter().zip(&tans) {
        let t_len = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        let dot = n[0] * t[0] + n[1] * t[1] + n[2] * t[2];
        assert!((t_len - 1.0).abs() < 1e-3, "non-unit tangent len={t_len}");
        assert!(
            dot.abs() < 1e-3,
            "tangent not orthogonal to normal: dot={dot}"
        );
        assert!(
            (t[3].abs() - 1.0).abs() < 1e-6,
            "invalid handedness w={}",
            t[3]
        );
    }

    // 3. Radial spun-metal mesh infers translated revolution center (-8.8mm, -22.5mm) -> Y-up (-0.0088, z, +0.0225)
    let scene_glb = scene.export_scene_glb_bytes(true).expect("scene glb");
    let (sjson, sbin) = parse_glb_chunks(&scene_glb);
    let btn_mesh_idx = sjson["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"].as_str() == Some("button"))
        .and_then(|n| n["mesh"].as_u64())
        .expect("button node mesh") as usize;
    let battrs = &sjson["meshes"][btn_mesh_idx]["primitives"][0]["attributes"];
    let bpos = read_accessor_f32::<3>(&sjson, sbin, battrs["POSITION"].as_u64().unwrap() as usize);
    let bnrm = read_accessor_f32::<3>(&sjson, sbin, battrs["NORMAL"].as_u64().unwrap() as usize);
    let btan = read_accessor_f32::<4>(&sjson, sbin, battrs["TANGENT"].as_u64().unwrap() as usize);

    // In Y-up metres: Sculta (x=-8.8mm, y=-22.5mm, z) -> glTF (x=-0.0088, y=z_m, z=+0.0225)
    let cx = -0.0088f32;
    let cz = 0.0225f32;
    let mut checked_cap_ring = 0usize;
    for ((p, n), t) in bpos.iter().zip(&bnrm).zip(&btan) {
        let rx = p[0] - cx;
        let rz = p[2] - cz;
        let r = rx.hypot(rz);
        // Top horizontal cap vertices in Y-up have normal ~ (0, +1, 0) and radius > 2mm
        if n[1] > 0.98 && r > 0.002 {
            let radial_dot = (rx * t[0] + rz * t[2]) / r;
            assert!(
                radial_dot.abs() < 1e-3,
                "spun-metal tangent must be circumferential (orthogonal to radial spoke): dot={radial_dot}"
            );
            checked_cap_ring += 1;
        }
    }
    assert!(
        checked_cap_ring >= 40,
        "expected >=40 top-cap ring vertices, got {checked_cap_ring}"
    );
}

#[test]
fn test_decal_anchor_obb_transforms_and_gltf_extras() {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        units("mm")
        laser_box = box(14, 30, 6, z0=0)
          | decal_anchor("caution", size=(10.5, 18.7), at=(0, -4, 6), normal=top, up=-x, mode="foil_sticker")
          | move(13.6, -25.2, 25.8)

        cheek = box(10, 10, 2)
          | decal_anchor("danger", size=(7.0, 4.8, 1.2), at=(0, 0, 1), mode="foil_sticker")
          | rot(0, 12, 0)
          | move(-13.4, 0.5, 25.0)
        "#,
    )
    .expect("eval initial parts with decals");

    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"decal_anchor("serial_no", part="laser_box", size=(1.5, 12.0), at=(6.6, -25.2, 29.0), normal=left, up=-y, mode="silkscreen")"#,
    )
    .expect("eval standalone decal anchor");

    let glb = scene
        .export_scene_glb_bytes(true)
        .expect("export scene glb with decals");
    let (root, _) = parse_glb_chunks(&glb);

    let decals = root["asset"]["extras"]["sculta_decals"]
        .as_array()
        .expect("asset.extras.sculta_decals array");
    assert_eq!(decals.len(), 3, "expected 3 world-space decals: {decals:?}");

    let caution = decals
        .iter()
        .find(|d| d["name"].as_str() == Some("caution"))
        .expect("caution decal");
    assert_eq!(caution["part"].as_str(), Some("laser_box"));
    assert_eq!(caution["mode"].as_str(), Some("foil_sticker"));
    // (0 + 13.6, -4 - 25.2, 6 + 25.8) mm = (13.6, -29.2, 31.8) mm -> Y-up m: [0.0136, 0.0318, 0.0292]
    let orig = caution["origin"].as_array().unwrap();
    assert!((orig[0].as_f64().unwrap() - 0.0136).abs() < 1e-6);
    assert!((orig[1].as_f64().unwrap() - 0.0318).abs() < 1e-6);
    assert!((orig[2].as_f64().unwrap() - 0.0292).abs() < 1e-6);

    // Check right-handed orthonormal basis (`right × up == normal`) on rotated `danger` anchor
    let danger = decals
        .iter()
        .find(|d| d["name"].as_str() == Some("danger"))
        .expect("danger decal");
    let v3 = |k: &str| -> [f64; 3] {
        let a = danger[k].as_array().unwrap();
        [
            a[0].as_f64().unwrap(),
            a[1].as_f64().unwrap(),
            a[2].as_f64().unwrap(),
        ]
    };
    let r = v3("right");
    let u = v3("up");
    let n = v3("normal");
    let cross = [
        r[1] * u[2] - r[2] * u[1],
        r[2] * u[0] - r[0] * u[2],
        r[0] * u[1] - r[1] * u[0],
    ];
    for c in 0..3 {
        assert!(
            (cross[c] - n[c]).abs() < 1e-6,
            "rotated decal basis not right-handed orthonormal: right={r:?} up={u:?} normal={n:?}"
        );
    }

    // Undo removes standalone `serial_no` decal cleanly
    scene.undo().expect("undo standalone decal_anchor");
    assert_eq!(
        scene.get_part("laser_box").unwrap().decal_anchors().len(),
        1
    );
}

#[test]
fn test_coplanar_boolean_cad_normals_and_exact_loft_corners() {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(
        &mut scene,
        Dialect::Pipe,
        r#"
        units("mm")
        deck = box(14, 30, 6, z0=0)
          | bevel(vertical, 1.8, segs=4)
          | bevel(top_rim, 0.85, segs=3)
          | cut(box(7.5, 1.35, 4.2, at=(-3.5, 10.0, 5.2)))
          | cut(box(11.0, 18.0, 0.4, at=(0, -4.0, 6.0)))
          | smooth(36)

        wing = loft([
          (0.0,  [(0.0, -10.0), (4.0, -10.0), (4.0, 20.0), (0.0, 20.0)]),
          (12.0, [(-2.0, -4.0), (2.0, -4.0),  (2.0, 20.0), (-2.0, 20.0)]),
          (24.0, [(-3.0,  2.0), (1.0,  2.0),  (1.0, 18.0), (-3.0, 18.0)])
        ], exact=true, align=false)
        "#,
    )
    .expect("eval deck & exact loft");

    let wing = scene.get_part("wing").expect("wing");
    assert_eq!(
        wing.verts.len(),
        12,
        "exact=true 3x4 loft must preserve all 12 corner vertices verbatim"
    );
    assert!(MeshInvariants::compute(wing).is_valid_solid());

    // Every corner of every flat top-deck triangle (z = 6.0mm) must keep exact +Z normal (0, +1, 0 in Y-up)
    let deck = scene.get_part("deck").expect("deck");
    let cn = deck.compute_corner_normals();
    let mut checked_top = 0usize;
    for (fi, face_cn) in cn.iter().enumerate() {
        let fnrm = deck.face_normal(fi);
        if fnrm.z > 0.9999 {
            for &n in face_cn {
                assert!(
                    n.z > 0.99999,
                    "boolean-fragmented flat CAD top face corner tilted by bevel: {n:?}"
                );
                checked_top += 1;
            }
        }
    }
    assert!(checked_top >= 12);
}
