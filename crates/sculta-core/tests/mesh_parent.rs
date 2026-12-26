//! A part whose own path is another part's group is that group's glTF node, not a sibling of an
//! empty node of the same name. From upstream pull request #216 by morelandjo.

use sculta_core::primitives::make_box;
use sculta_core::{Pivot, Scene};
use serde_json::Value;

fn document(scene: &Scene) -> Value {
    let glb = scene.export_scene_bytes("glb").expect("scene glb");
    let json_len = u32::from_le_bytes(glb[12..16].try_into().expect("length")) as usize;
    serde_json::from_slice(&glb[20..20 + json_len]).expect("document")
}

/// The tree under a node as `name*(child child)`, a star marking a mesh.
fn tree(doc: &Value, node: &Value) -> String {
    let n = &doc["nodes"][node.as_u64().expect("index") as usize];
    let kids: Vec<String> = n["children"].as_array().into_iter().flatten().map(|c| tree(doc, c)).collect();
    let star = if n["mesh"].is_u64() { "*" } else { "" };
    let own = format!("{}{star}", n["name"].as_str().expect("name"));
    if kids.is_empty() { own } else { format!("{own}({})", kids.join(" ")) }
}

fn trees(scene: &Scene) -> Vec<String> {
    let doc = document(scene);
    doc["scenes"][0]["nodes"].as_array().expect("roots").iter().map(|r| tree(&doc, r)).collect()
}

fn scene(parts: &[(&str, &str)]) -> Scene {
    let mut s = Scene::new();
    for (i, (name, group)) in parts.iter().enumerate() {
        // Boxes of other sizes share one mesh by scaling it, which a parent may not do.
        s.set_part(*name, make_box(1.0 + i as f64, 1.0, 1.0, 1)).expect("part");
        if !group.is_empty() {
            s.set_part_group(name, group).expect("group");
        }
    }
    s
}

#[test]
fn a_part_holds_its_detail_levels() {
    let s = scene(&[("body", ""), ("body_COL", "body"), ("body_LOD1", "body")]);
    assert_eq!(trees(&s), ["body*(body_COL* body_LOD1*)"]);
}

#[test]
fn the_order_of_names_and_the_depth_do_not_matter() {
    let s = scene(&[("aaa", "city/zzz"), ("deep", "city/zzz/aaa"), ("zzz", "city"), ("other", "")]);
    assert_eq!(trees(&s), ["city(zzz*(aaa*(deep*)))", "other*"]);
    // The boxes that hold nothing still share a mesh.
    assert_eq!(document(&s)["meshes"].as_array().expect("meshes").len(), 2);
}

#[test]
fn a_part_moved_by_its_pivot_keeps_a_node_of_its_own() {
    // The children are placed from their parent node, so a pivot may not move that node alone.
    let hinge = Pivot::Point([1.0, 2.0, 3.0]);
    let mut body = make_box(1.0, 1.0, 1.0, 1);
    body.pivot = Some(hinge);
    let mut s = scene(&[("knob", "body")]);
    s.set_part("body", body).expect("part");
    assert_eq!(trees(&s), ["body(knob*)", "body*"]);
    // With the group turning about the same point, one node serves both again.
    s.set_group_pivot("body", hinge).expect("group pivot");
    assert_eq!(trees(&s), ["body*(knob*)"]);
    let doc = document(&s);
    let body = doc["nodes"].as_array().expect("nodes").iter().find(|n| n["name"] == "body").expect("body");
    assert_eq!(body["translation"], serde_json::json!([1.0, 3.0, -2.0]));
    let knob = doc["nodes"].as_array().expect("nodes").iter().find(|n| n["name"] == "knob").expect("knob");
    assert_eq!(knob["translation"], serde_json::json!([-1.0, -3.0, 2.0]));
}

#[test]
fn a_mesh_parent_reads_back_with_and_without_frames() {
    let s = scene(&[("body", ""), ("knob", "body")]);
    for frames in [false, true] {
        let mut again = Scene::new();
        again.insert_asset("s.glb", s.export_scene_bytes("glb").expect("scene glb"));
        again.import_glb_scene("s.glb", None, frames).expect("read back");
        assert_eq!(again.part_group("knob"), Some("body"));
        assert_eq!(trees(&again), ["body*(knob*)"], "frames={frames}");
    }
}

#[test]
fn a_slash_in_a_part_name_is_no_path() {
    let s = scene(&[("a/b", ""), ("c", "a/b")]);
    assert_eq!(trees(&s), ["a/b*", "a(b(c*))"]);
}
