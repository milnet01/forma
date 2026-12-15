use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn strict_unions_preserve_point_and_edge_contacts() {
    let cases = [
        (
            "p = box(2,2,2) | add(box(1,1,1), at=(1.5,1.5,1.5))",
            9.0,
            0,
            [2.0, 2.0, 2.0],
        ),
        (
            "p = cyl(1,2,segs=64) | add(box(2,2,2),at=(2,0,0))",
            8.0 + 64.0 * (std::f64::consts::TAU / 64.0).sin(),
            0,
            [3.0, 1.0, 1.0],
        ),
        (
            "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1,1,segs=4))",
            14.0,
            1,
            [2.0, 2.0, 0.5],
        ),
    ];
    for (src, ideal, genus, max) in cases {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let obs = eval_script(&mut scene, Dialect::Pipe, src).unwrap();
        let part = &obs.parts["p"];
        assert!(obs.ok && part.watertight && part.consistent_winding, "{src}");
        assert_eq!(part.components, 2, "{src}");
        assert_eq!(part.genus, genus, "{src}");
        assert_eq!(part.bbox_max, max, "{src}");
        assert!((part.volume - ideal).abs() < 1e-9, "{src}: {}", part.volume);
    }
}
