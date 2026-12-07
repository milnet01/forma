//! INV-4: box and cylinder UVs are to real-world scale in the scene unit.

mod common;

use common::*;
use serde_json::json;

/// (min, max) of u and v over the vertices whose export-frame normal passes `keep`.
fn uv_spans(script: &str, project: &str, keep: impl Fn(&[f32]) -> bool) -> ([f32; 2], [f32; 2]) {
    let set =
        json!({ "materials": { "w": { "base": "base.png", "project": project, "tile": 250 } } });
    let (_, glb) = run_ok(&request(
        script,
        set,
        scratch(&format!("proj-{project}")).join("a.glb"),
    ));
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for (_, p) in primitives_of(&glb, materials_named(&glb, "w")[0]) {
        let nrm = attr(&glb, &p, "NORMAL", 3);
        let uv = attr(&glb, &p, "TEXCOORD_0", 2);
        for v in 0..uv.len() / 2 {
            if keep(&nrm[3 * v..3 * v + 3]) {
                for k in 0..2 {
                    lo[k] = lo[k].min(uv[2 * v + k]);
                    hi[k] = hi[k].max(uv[2 * v + k]);
                }
            }
        }
    }
    ([hi[0] - lo[0], hi[1] - lo[1]], lo)
}

#[test]
fn box_top_face_spans_length_over_tile_in_millimetres() {
    // Z-up top face is +Y in the export frame.
    let (span, _) = uv_spans(
        r#"units("mm")
a = box(1000, 500, 100) | mat("w")"#,
        "box",
        |n| n[1] > 0.9,
    );
    assert!((span[0] - 4.0).abs() < 1e-4, "u span {}", span[0]);
    assert!((span[1] - 2.0).abs() < 1e-4, "v span {}", span[1]);
}

#[test]
fn cylinder_wraps_its_circumference_over_tile() {
    // Radius 159.155 mm gives a 1000 mm circumference: 4 repeats of 250 mm.
    let (span, _) = uv_spans(
        r#"units("mm")
a = cyl(159.155, 200, segs=64) | mat("w")"#,
        "cylinder",
        |n| n[1].abs() < 0.5,
    );
    assert!((span[0] - 4.0).abs() < 1e-3, "u span {}", span[0]);
    assert!((span[1] - 0.8).abs() < 1e-3, "v span {}", span[1]);
}

#[test]
fn no_cylinder_side_triangle_jumps_across_the_seam() {
    let set =
        json!({ "materials": { "w": { "base": "base.png", "project": "cylinder", "tile": 250 } } });
    let (_, glb) = run_ok(&request(
        r#"units("mm")
a = cyl(159.155, 200, segs=64) | mat("w")"#,
        set,
        scratch("seam").join("a.glb"),
    ));
    for (_, p) in primitives_of(&glb, materials_named(&glb, "w")[0]) {
        let uv = attr(&glb, &p, "TEXCOORD_0", 2);
        let nrm = attr(&glb, &p, "NORMAL", 3);
        let idx = glb
            .read_indices(p["indices"].as_u64().expect("indices") as usize)
            .expect("indices");
        // Side triangles only: the flat caps are box-projected and may span more.
        for tri in idx
            .chunks_exact(3)
            .filter(|t| t.iter().all(|&i| nrm[3 * i as usize + 1].abs() < 0.5))
        {
            let us: Vec<f32> = tri.iter().map(|&i| uv[2 * i as usize]).collect();
            let span = us.iter().copied().fold(f32::NEG_INFINITY, f32::max)
                - us.iter().copied().fold(f32::INFINITY, f32::min);
            assert!(span < 1.0, "a triangle spans {span} in u");
        }
    }
}

#[test]
fn keep_uses_the_scripts_own_uvs() {
    let set = json!({ "materials": { "w": { "base": "base.png", "project": "keep" } } });
    let (outcome, glb) = run_ok(&request(
        r#"a = box(1,1,1) | mat("w") | unwrap()"#,
        set,
        scratch("keep").join("a.glb"),
    ));
    assert!(outcome.text.contains("w: base, keep"), "{}", outcome.text);
    let prims = primitives_of(&glb, materials_named(&glb, "w")[0]);
    assert!(prims
        .iter()
        .all(|(_, p)| p["attributes"]["TEXCOORD_0"].is_u64()));
}
