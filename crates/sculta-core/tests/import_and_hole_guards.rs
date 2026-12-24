//! Checks that hold across every caller: extruded holes stay inside their outline, and an
//! imported file is size-capped and reads side files only from its own folder.

use sculta_core::curves::make_extrude_2d_with_holes;
use sculta_core::import::{import_mesh_bytes, read_3mf_parts, read_wrl_parts};
use sculta_core::invariants::MeshInvariants;
use sculta_core::ops::shell_solid;
use sculta_core::primitives::make_gear;
use sculta_core::Scene;

#[test]
fn svg_import_refuses_overlapping_holes() {
    let svg = |second: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z M4 4H10V10H4Z {second}"/></svg>"#
        )
    };
    let ok = import_mesh_bytes(svg("M18 5H12V9H18Z").as_bytes(), "svg").expect("two separate holes");
    let inv = MeshInvariants::compute(&ok);
    assert!(inv.watertight && inv.volume.abs() > 0.0);
    let err = import_mesh_bytes(svg("M14 5H8V9H14Z").as_bytes(), "svg").expect_err("holes overlap");
    assert!(err.contains("overlap"), "{err}");
}

#[test]
fn gear_bore_may_not_cut_the_flats_between_teeth() {
    // Root radius 0.75, but the straight root edges come within 0.736 of the axis.
    let err = make_gear(4, 1.0, 1.0, 20.0, 0.745, 1).expect_err("the bore pokes through");
    assert!(err.contains("bore radius"), "{err}");
    let ok = make_gear(4, 1.0, 1.0, 20.0, 0.7, 1).expect("a smaller bore fits");
    assert!(MeshInvariants::compute(&ok).watertight);
}

#[test]
fn shell_refuses_a_hole_wall_landing_on_the_inner_outline() {
    let plate = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    // Growing the hole by the wall thickness puts one side exactly on the inner outline.
    for (x0, x1) in [(2.0, 5.0), (5.0, 8.0)] {
        let hole = vec![(x0, 3.0), (x0, 6.0), (x1, 6.0), (x1, 3.0)];
        let solid = make_extrude_2d_with_holes(&plate, &[hole], 0.0, 4.0, 1).unwrap();
        for open in [true, false] {
            let err = shell_solid(&solid, 1.0, open, 2).expect_err("no wall is left between");
            assert!(err.contains("wall clearance"), "x {x0}..{x1}, open={open}: {err}");
            let ok = shell_solid(&solid, 0.5, open, 2).expect("a thinner wall fits");
            assert!(MeshInvariants::compute(&ok).watertight);
        }
    }
}

#[test]
fn oversize_model_files_are_refused_by_size() {
    let dir = std::env::temp_dir().join(format!("sculta_oversize_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["gltf", "3mf", "obj"] {
        let path = dir.join(format!("big.{ext}"));
        // Sparse: it takes no disk space.
        std::fs::File::create(&path).unwrap().set_len(65 * 1024 * 1024).unwrap();
        let err = Scene::new().load_asset_mesh(path.to_str().unwrap()).expect_err("too big");
        assert!(err.contains("exceeds max import size"), "{ext}: {err}");
        let opts = sculta_core::convert::ConvertOptions::new();
        let err = sculta_core::convert::load_scene_from_file(&path, None, &opts).err().expect("too big");
        assert!(err.to_string().contains("exceeds max import size"), "convert {ext}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn gltf_side_files_are_read_only_from_the_model_folder() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("sculta_gltf_side_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();

    let mut bin = Vec::new();
    for p in [[0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        p.iter().for_each(|v| bin.extend(v.to_le_bytes()));
    }
    for i in [0u16, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3] {
        bin.extend(i.to_le_bytes());
    }
    std::fs::write(base.join("outside.bin"), &bin).unwrap();
    std::fs::write(root.join("own.bin"), &bin).unwrap();
    symlink(base.join("outside.bin"), root.join("away.bin")).unwrap();
    symlink("own.bin", root.join("near.bin")).unwrap();

    let mut scene = Scene::new();
    scene.set_fs_import_roots(vec![root.clone()]);
    let load = |uri: &str| {
        let gltf = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"uri":"{uri}","byteLength":72}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":48}},{{"buffer":0,"byteOffset":48,"byteLength":24}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"}},
            {{"bufferView":1,"componentType":5123,"count":12,"type":"SCALAR"}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#
        );
        let path = root.join("model.gltf");
        std::fs::write(&path, gltf).unwrap();
        scene.load_asset_mesh(path.to_str().unwrap())
    };
    for uri in ["own.bin", "near.bin"] {
        assert_eq!(load(uri).unwrap_or_else(|e| panic!("{uri}: {e}")).verts.len(), 4);
    }
    let err = load("away.bin").expect_err("the file is outside the model's folder");
    assert!(err.contains("must stay in the model's folder"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A ZIP of stored entries; the central directory lists each of `listed` as (entry, name).
fn stored_zip(entries: &[(&str, &[u8])], listed: &[(usize, &str)]) -> Vec<u8> {
    let crc32 = |data: &[u8]| {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
            }
        }
        !crc
    };
    let u16le = |out: &mut Vec<u8>, v: u16| out.extend_from_slice(&v.to_le_bytes());
    let u32le = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let mut zip = Vec::new();
    let mut offsets = Vec::new();
    for &(name, data) in entries {
        offsets.push(zip.len() as u32);
        u32le(&mut zip, 0x0403_4B50);
        for v in [20u16, 0, 0, 0, 0] {
            u16le(&mut zip, v);
        }
        for v in [crc32(data), data.len() as u32, data.len() as u32] {
            u32le(&mut zip, v);
        }
        u16le(&mut zip, name.len() as u16);
        u16le(&mut zip, 0);
        zip.extend_from_slice(name.as_bytes());
        zip.extend_from_slice(data);
    }
    let mut dir = Vec::new();
    for &(i, name) in listed {
        let data = entries[i].1;
        u32le(&mut dir, 0x0201_4B50);
        for v in [20u16, 20, 0, 0, 0, 0] {
            u16le(&mut dir, v);
        }
        for v in [crc32(data), data.len() as u32, data.len() as u32] {
            u32le(&mut dir, v);
        }
        for v in [name.len() as u16, 0, 0, 0, 0] {
            u16le(&mut dir, v);
        }
        u32le(&mut dir, 0);
        u32le(&mut dir, offsets[i]);
        dir.extend_from_slice(name.as_bytes());
    }
    let (dir_off, dir_len) = (zip.len() as u32, dir.len() as u32);
    zip.extend_from_slice(&dir);
    u32le(&mut zip, 0x0605_4B50);
    for v in [0u16, 0, listed.len() as u16, listed.len() as u16] {
        u16le(&mut zip, v);
    }
    u32le(&mut zip, dir_len);
    u32le(&mut zip, dir_off);
    u16le(&mut zip, 0);
    zip
}

fn three_mf(resources: &str, build: &str) -> Vec<u8> {
    let model = format!(
        r#"<model unit="millimeter"><resources>{resources}</resources><build>{build}</build></model>"#
    );
    let name = "3D/3dmodel.model";
    stored_zip(&[(name, model.as_bytes())], &[(0, name)])
}

/// Object 1: a tetrahedron, its four triangles written `repeat` times.
fn tetrahedron_object(repeat: usize) -> String {
    let tris = concat!(
        r#"<triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/>"#,
        r#"<triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/>"#,
    )
    .repeat(repeat);
    format!(
        concat!(
            r#"<object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/>"#,
            r#"<vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="1"/></vertices>"#,
            r#"<triangles>{}</triangles></mesh></object>"#,
        ),
        tris
    )
}

fn import_error(bytes: &[u8], ext: &str) -> String {
    import_mesh_bytes(bytes, ext).expect_err("the file is refused")
}

#[test]
fn svg_numbers_after_a_close_command_are_skipped() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0H4V4Z5 6"/></svg>"#;
    import_mesh_bytes(svg.as_bytes(), "svg").expect("the closed outline still loads");
}

#[test]
fn threemf_placements_are_limited() {
    let mut nested = tetrahedron_object(1);
    for id in 2..10 {
        let one = format!(r#"<component objectid="{}"/>"#, id - 1).repeat(4);
        nested.push_str(&format!(r#"<object id="{id}"><components>{one}</components></object>"#));
    }
    let err = import_error(&three_mf(&nested, r#"<item objectid="9"/>"#), "3mf");
    assert!(err.contains("16384"), "{err}");

    let plate = |copies: usize| {
        let items = r#"<item objectid="1"/>"#.repeat(copies);
        read_3mf_parts(&three_mf(&tetrahedron_object(2_500), &items))
    };
    let (_, parts) = plate(30).expect("300,000 faces over all copies");
    assert_eq!(parts.len(), 30);
    let err = plate(101).expect_err("1,010,000 faces");
    assert!(err.contains("max face budget (1000000)"), "{err}");
}

#[test]
fn ply_element_counts_are_limited() {
    let head = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\n\
                property float z\nelement face 1\nproperty list uchar int vertex_indices\n";
    let body = "end_header\n0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n";
    let huge = format!("{head}element junk 18446744073709551615\nproperty uchar q\n{body}");
    import_mesh_bytes(huge.as_bytes(), "ply").expect("the listed lines are all there is");

    let twice = format!("{head}element vertex 3\n{body}");
    let err = import_error(twice.as_bytes(), "ply");
    assert!(err.contains("more than one 'vertex'"), "{err}");

    let mut binary = head.replace("ascii", "binary_little_endian").into_bytes();
    binary.extend_from_slice(b"element junk 18446744073709551615\nend_header\n");
    for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        binary.extend_from_slice(&v.to_le_bytes());
    }
    binary.push(3);
    for i in [0i32, 1, 2] {
        binary.extend_from_slice(&i.to_le_bytes());
    }
    import_mesh_bytes(&binary, "ply").expect("an element with no properties takes no bytes");
}

#[test]
fn dae_instances_share_one_face_budget() {
    let triangles = "0 1 2 ".repeat(10_000);
    let dae = |copies: usize| format!(
        concat!(
            r##"<COLLADA><library_geometries><geometry id="g"><mesh>"##,
            r##"<source id="p"><float_array count="9">0 0 0 1 0 0 0 1 0</float_array></source>"##,
            r##"<vertices id="v"><input semantic="POSITION" source="#p"/></vertices>"##,
            r##"<triangles><input semantic="VERTEX" source="#v" offset="0"/><p>{}</p></triangles>"##,
            r##"</mesh></geometry></library_geometries><library_visual_scenes><visual_scene>"##,
            r##"<node>{}</node></visual_scene></library_visual_scenes></COLLADA>"##,
        ),
        triangles,
        r##"<instance_geometry url="#g"/>"##.repeat(copies)
    );
    import_mesh_bytes(dae(30).as_bytes(), "dae").expect("300,000 faces over all copies");
    let err = import_error(dae(101).as_bytes(), "dae");
    assert!(err.contains("max face budget (1000000)"), "{err}");
}

#[test]
fn fbx_child_nodes_stay_inside_their_parent() {
    let mut fbx = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    fbx.extend_from_slice(&7400u32.to_le_bytes());
    // A parent ending at byte 55 holding a child that claims to end at byte 68.
    for end in [55u32, 68] {
        for v in [end, 0, 0] {
            fbx.extend_from_slice(&v.to_le_bytes());
        }
        fbx.extend_from_slice(&[1, b'A']);
    }
    fbx.resize(80, 0);
    let err = import_error(&fbx, "fbx");
    assert!(err.contains("end offset out of bounds"), "{err}");
}

#[test]
fn wrl_unbracketed_child_is_read_once() {
    let shape = "children Shape { geometry IndexedFaceSet { \
                 coord Coordinate { point [ 0 0 0, 1 0 0, 0 1 0 ] } coordIndex [ 0 1 2 -1 ] } }";
    let wrl = format!("#VRML V2.0 utf8\nTransform {{ {shape} {shape} }}");
    let parts = read_wrl_parts(wrl.as_bytes(), true).expect("two shapes");
    assert_eq!(parts.len(), 2);
}

#[test]
fn out_of_range_numbers_are_errors_not_panics() {
    let box_3mf = tetrahedron_object(1).replace(r#"<object id="1">"#, r#"<object id="1" pid="5" pindex="0">"#);
    let colors = "<basematerials id=\"5\"><base name=\"c\" displaycolor=\"#a\u{e9}bcd\"/></basematerials>";
    let file = three_mf(&format!("{colors}{box_3mf}"), r#"<item objectid="1"/>"#);
    import_mesh_bytes(&file, "3mf").expect("an unreadable colour leaves the default");

    let off = format!("OFF\n3 1 0\n0 0 0\n1 0 0\n0 1 0\n{} 0 1 2\n", usize::MAX);
    let err = import_error(off.as_bytes(), "off");
    assert!(err.contains("missing vertex indices"), "{err}");

    let dae = |offset: usize, vcount: &str| {
        format!(
            concat!(
                r##"<COLLADA><library_geometries><geometry id="g"><mesh>"##,
                r##"<source id="p"><float_array count="9">0 0 0 1 0 0 0 1 0</float_array></source>"##,
                r##"<vertices id="v"><input semantic="POSITION" source="#p"/></vertices>"##,
                r##"<polylist><input semantic="VERTEX" source="#v" offset="{}"/>"##,
                r##"<vcount>{}</vcount><p>0 1 2</p></polylist>"##,
                r##"</mesh></geometry></library_geometries></COLLADA>"##,
            ),
            offset, vcount
        )
    };
    let err = import_error(dae(usize::MAX, "3").as_bytes(), "dae");
    assert!(err.contains("offset exceeds 64"), "{err}");
    let err = import_error(dae(0, &format!("3 {}", usize::MAX)).as_bytes(), "dae");
    assert!(err.contains("vcount entry is too large"), "{err}");

    let usda = "#usda 1.0\ndef Mesh \"m\" {\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n \
                int[] faceVertexCounts = [3, 1e30]\n int[] faceVertexIndices = [0, 1, 2]\n}\n";
    let err = import_error(usda.as_bytes(), "usda");
    assert!(err.contains("truncated"), "{err}");
}

#[test]
fn faces_and_drawings_have_size_limits() {
    let corners = 10_001;
    let points = "v 0 0 0\n".repeat(3);
    let obj = format!("{points}f{}\n", " 1 2 3".repeat(corners / 3 + 1));
    let err = import_error(obj.as_bytes(), "obj");
    assert!(err.contains("more than 10000 corners"), "{err}");
    let off = format!("OFF\n3 1 0\n0 0 0\n1 0 0\n0 1 0\n{corners}{}\n", " 0".repeat(corners));
    let err = import_error(off.as_bytes(), "off");
    assert!(err.contains("more than 10000 corners"), "{err}");
}

#[test]
fn dxf_outlines_load_among_many_loose_lines() {
    let line = |a: (f64, f64), b: (f64, f64)| {
        format!("0\nLINE\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a.0, a.1, b.0, b.1)
    };
    let mut lines = String::new();
    for i in 0..60_000 {
        let x = 100.0 + f64::from(i);
        lines.push_str(&line((x, 0.0), (x, 1.0)));
    }
    // A square, with its sides out of order and one of them reversed.
    for (a, b) in [((0., 0.), (4., 0.)), ((4., 4.), (0., 4.)), ((4., 4.), (4., 0.)), ((0., 4.), (0., 0.))] {
        lines.push_str(&line(a, b));
    }
    let dxf = format!("0\nSECTION\n2\nENTITIES\n{lines}0\nENDSEC\n0\nEOF\n");
    let mesh = import_mesh_bytes(dxf.as_bytes(), "dxf").expect("the square loads");
    let size = mesh.aabb().size();
    assert!((size.x - 4.0).abs() < 1e-9 && (size.y - 4.0).abs() < 1e-9, "{size:?}");
}

#[test]
fn zip_entries_may_not_share_data() {
    let data = [b' '; 600];
    let zip = stored_zip(&[("a.model", &data[..])], &[(0, "a.model"), (0, "b.model")]);
    let err = import_error(&zip, "3mf");
    assert!(err.contains("entries overlap"), "{err}");
}

#[test]
fn glb_repeats_are_limited() {
    let glb = |nodes: String, bin_len: usize| {
        let mut json = format!(
            concat!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{len}}}],"#,
                r#""bufferViews":[{{"buffer":0,"byteLength":{len}}}],"#,
                r#""accessors":[{{"bufferView":0,"componentType":5121,"count":{count},"type":"VEC3"}}],"#,
                r#""meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"#,
                r#""nodes":[{nodes}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            ),
            len = bin_len,
            count = bin_len / 3,
            nodes = nodes
        )
        .into_bytes();
        json.resize(json.len().next_multiple_of(4), b' ');
        let mut out = b"glTF".to_vec();
        let total = 12 + 8 + json.len() + 8 + bin_len;
        for v in [2, total as u32, json.len() as u32, 0x4E4F_534A] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&json);
        out.extend_from_slice(&(bin_len as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.resize(total, 0);
        out
    };

    let children = vec!["0"; 20_000].join(",");
    let err = import_error(&glb(format!(r#"{{"children":[{children}]}}"#), 12), "glb");
    assert!(err.contains("max traversal budget (16384"), "{err}");

    // 200,004 positions placed by sixteen nodes.
    let children: Vec<String> = (1..=16).map(|i| i.to_string()).collect();
    let nodes = format!(r#"{{"children":[{}]}}{}"#, children.join(","), r#",{"mesh":0}"#.repeat(16));
    let err = import_error(&glb(nodes, 600_012), "glb");
    assert!(err.contains("total position budget (3000000;"), "{err}");
}

#[test]
fn fbx_arrays_share_one_budget() {
    let mut fbx = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    fbx.extend_from_slice(&7400u32.to_le_bytes());
    let name = b"PolygonVertexIndex";
    // A one-element array, then one declaring the whole 64 MiB.
    let mut props = Vec::new();
    for (len, data) in [(1u32, &[0u8; 4][..]), (16 * 1024 * 1024, &[][..])] {
        props.push(b'i');
        for v in [len, 0, data.len() as u32] {
            props.extend_from_slice(&v.to_le_bytes());
        }
        props.extend_from_slice(data);
    }
    let end = fbx.len() + 13 + name.len() + props.len();
    for v in [end as u32, 2, props.len() as u32] {
        fbx.extend_from_slice(&v.to_le_bytes());
    }
    fbx.push(name.len() as u8);
    fbx.extend_from_slice(name);
    fbx.extend_from_slice(&props);
    let err = import_error(&fbx, "fbx");
    assert!(err.contains("exceed their total budget (67108864 bytes)"), "{err}");
}

#[test]
fn fbx_copies_of_one_geometry_are_limited() {
    let indices = vec!["-1"; 10_000].join(",");
    let mut models = String::new();
    let mut links = String::new();
    for id in 2..403 {
        models.push_str(&format!("Model: {id}, \"Model::m\", \"Mesh\" {{\n}}\n"));
        links.push_str(&format!("C: \"OO\", 1, {id}\n"));
    }
    let fbx = format!(
        "Objects: {{\nGeometry: 1, \"Geometry::g\", \"Mesh\" {{\nVertices: *3 {{\na: 0,0,0\n}}\n\
         PolygonVertexIndex: *10000 {{\na: {indices}\n}}\n}}\n{models}}}\nConnections: {{\n{links}}}\n"
    );
    let err = import_error(fbx.as_bytes(), "fbx");
    assert!(err.contains("over all copies"), "{err}");
}

#[test]
fn repeated_names_and_entities_read_as_before() {
    let object = tetrahedron_object(1).replace(r#"<object id="1">"#, r#"<object id="1" name="&&&amp;">"#);
    let items = r#"<item objectid="1"/>"#.repeat(3);
    let (_, parts) = read_3mf_parts(&three_mf(&object, &items)).expect("three copies");
    let names: Vec<&str> = parts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["&&&", "&&&_2", "&&&_3"]);
}

#[test]
fn polylists_and_braces_are_checked() {
    let dae = concat!(
        r##"<COLLADA><library_geometries><geometry id="g"><mesh>"##,
        r##"<polylist><vcount>3</vcount><p>0 1 2</p><p>0 1 2</p></polylist>"##,
        r##"</mesh></geometry></library_geometries></COLLADA>"##,
    );
    let err = import_error(dae.as_bytes(), "dae");
    assert!(err.contains("more than one <p>"), "{err}");

    let usda = format!("#usda 1.0\n{}", "def Xform \"a\" {\n".repeat(100));
    let err = import_error(usda.as_bytes(), "usda");
    assert!(err.contains("more than 64 unclosed brackets"), "{err}");
}
