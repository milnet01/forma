//! Checks that hold across every caller: extruded holes stay inside their outline, and an
//! imported file is size-capped and reads side files only from its own folder.

use sculta_core::curves::make_extrude_2d_with_holes;
use sculta_core::import::import_mesh_bytes;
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
