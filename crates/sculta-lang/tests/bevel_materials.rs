//! #173: bevel(vertical) rebuilds a prism; per-face materials must survive.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn issue_173_vertical_bevel_keeps_per_face_materials() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, r#"a = box(2,2,1) | mat("kirmizi", color=(1,0,0), faces="top") | bevel(vertical, 0.1)"#).unwrap();
    let m = s.get_part("a").unwrap();
    assert_eq!(m.materials.len(), 2, "both materials kept");
    let red = m.materials.iter().position(|x| x.color[0] > 0.99 && x.color[1] < 0.01).expect("red material") as u16;
    for (fi, f) in m.faces.iter().enumerate() {
        let n = m.face_normal(fi);
        assert_eq!(f.mat_id == red, n.z > 0.9, "only the top cap is red (face {fi}, normal {n:?})");
    }
}
