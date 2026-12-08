//! Shared helpers for the sculta-texture integration tests.
#![allow(dead_code, reason = "each test file uses a different subset")]

use sculta_texture::glb::{list, Glb};
use sculta_texture::pipeline::{run, Failure, Outcome, Request, DEFAULT_SIZE};
use sculta_texture::render::Camera;
use sculta_texture::roots::Roots;
use sculta_texture::texset::TextureSet;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub fn fixture(name: &str) -> PathBuf {
    fixtures().join(name)
}

/// A fresh, empty folder under cargo's test scratch area.
pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("sculta-texture")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// A request with image paths relative to the fixtures folder and no preview.
pub fn request(script: &str, set: Value, out: PathBuf) -> Request {
    Request {
        script: script.to_string(),
        textures: TextureSet::from_value(&set, &fixtures()).expect("valid texture set"),
        scene: false,
        strict: true,
        unit: None,
        out,
        render: None,
        camera: Camera::default(),
        size: DEFAULT_SIZE,
        roots: Roots::default(),
    }
}

pub fn run_ok(req: &Request) -> (Outcome, Glb) {
    let outcome = run(req).unwrap_or_else(|f: Failure| panic!("run failed: {}", f.message));
    let glb = Glb::parse(&outcome.glb).expect("output parses as GLB");
    (outcome, glb)
}

/// Indices of every glTF material with this name.
pub fn materials_named(glb: &Glb, name: &str) -> Vec<usize> {
    list(&glb.json, "materials")
        .iter()
        .enumerate()
        .filter(|(_, m)| m["name"].as_str() == Some(name))
        .map(|(i, _)| i)
        .collect()
}

/// The embedded image bytes a texture slot points at.
pub fn slot_image_bytes<'a>(glb: &'a Glb, slot: &Value) -> &'a [u8] {
    let tex = slot["index"].as_u64().expect("slot has an index") as usize;
    let image = glb.json["textures"][tex]["source"]
        .as_u64()
        .expect("texture has a source") as usize;
    let view = glb.json["images"][image]["bufferView"]
        .as_u64()
        .expect("image has a bufferView") as usize;
    glb.view_bytes(view).expect("view in range")
}

/// Every primitive using material `mat`, as (mesh index, primitive JSON).
pub fn primitives_of(glb: &Glb, mat: usize) -> Vec<(usize, Value)> {
    let mut out = Vec::new();
    for (mi, mesh) in list(&glb.json, "meshes").iter().enumerate() {
        for p in list(mesh, "primitives") {
            if p["material"].as_u64() == Some(mat as u64) {
                out.push((mi, p.clone()));
            }
        }
    }
    out
}

pub fn attr(glb: &Glb, prim: &Value, name: &str, width: usize) -> Vec<f32> {
    let acc = prim["attributes"][name]
        .as_u64()
        .unwrap_or_else(|| panic!("primitive lacks {name}")) as usize;
    glb.read_floats(acc, width).expect("accessor reads")
}
