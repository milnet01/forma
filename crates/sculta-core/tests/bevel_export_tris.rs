//! #226: polygon growth after `bevel` on game props must come from the bevel itself, never from
//! the exporters. For every bevelled prop below, each mesh format must carry exactly the
//! triangulated count that `MeshInvariants::tris` reports in memory, so any future export-time
//! tessellation shows up in CI.

use sculta_core::boolean::{boolean_op, BoolOp};
use sculta_core::export::export_mesh_bytes;
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::mesh::PolyMesh;
use sculta_core::ops::bevel_edges;
use sculta_core::primitives::{make_box, make_cylinder};
use sculta_core::selector::EdgeSelector;

fn box_with_hole() -> PolyMesh {
    let plate = make_box(2.0, 2.0, 1.0, 1);
    let bore = make_cylinder(0.4, 2.0, 32, 2);
    boolean_op(&plate, &bore, BoolOp::Difference, Some("hole"), 3).expect("plate minus bore")
}

fn stepped_union() -> PolyMesh {
    let base = make_box(2.0, 2.0, 0.5, 1);
    let mut top = make_box(1.0, 1.0, 0.5, 2);
    top.translate(Vec3::new(0.0, 0.0, 0.5));
    boolean_op(&base, &top, BoolOp::Union, Some("step"), 3).expect("stepped union")
}

/// Triangles in a binary STL: the u32 count after the 80-byte header, cross-checked against the
/// file length (84 + 50 bytes per facet).
fn stl_tris(bytes: &[u8]) -> usize {
    let n = u32::from_le_bytes(bytes[80..84].try_into().expect("STL header")) as usize;
    assert_eq!(
        bytes.len(),
        84 + 50 * n,
        "STL length disagrees with its facet count"
    );
    n
}

/// OBJ keeps polygons, so count the fan triangles each `f` record stands for.
fn obj_tris(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|l| l.strip_prefix("f "))
        .map(|f| f.split_whitespace().count().saturating_sub(2))
        .sum()
}

/// 3MF entries are stored uncompressed, so the model XML is searchable verbatim.
fn threemf_tris(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes).matches("<triangle ").count()
}

/// Sum `count / 3` over the index accessors of every triangle-list primitive in the GLB.
fn glb_tris(bytes: &[u8]) -> usize {
    assert_eq!(&bytes[0..4], b"glTF");
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().expect("GLB chunk length")) as usize;
    assert_eq!(&bytes[16..20], b"JSON");
    let doc: serde_json::Value =
        serde_json::from_slice(&bytes[20..20 + json_len]).expect("GLB JSON chunk");
    let accessors = doc["accessors"].as_array().expect("accessors");
    let mut tris = 0usize;
    for mesh in doc["meshes"].as_array().expect("meshes") {
        for prim in mesh["primitives"].as_array().expect("primitives") {
            assert_eq!(
                prim["mode"].as_u64().unwrap_or(4),
                4,
                "GLB primitive is not a triangle list"
            );
            let idx = prim["indices"].as_u64().expect("indexed primitive") as usize;
            let count = accessors[idx]["count"].as_u64().expect("accessor count") as usize;
            assert_eq!(count % 3, 0);
            tris += count / 3;
        }
    }
    tris
}

#[test]
fn bevelled_props_export_the_in_memory_triangle_count() {
    let props: Vec<(&str, PolyMesh)> = vec![
        ("box", make_box(2.0, 2.0, 2.0, 1)),
        ("box+hole", box_with_hole()),
        ("cyl32", make_cylinder(1.0, 2.0, 32, 1)),
        ("stepped", stepped_union()),
    ];
    let selectors: Vec<(&str, EdgeSelector)> = vec![
        ("vertical", EdgeSelector::Vertical),
        ("all", EdgeSelector::All),
        ("sharp", EdgeSelector::Sharp { min_deg: 35.0 }),
        ("top_rim", EdgeSelector::TopRim),
        ("bottom_rim", EdgeSelector::BottomRim),
        ("outer_rim", EdgeSelector::OuterRim),
    ];

    let mut checked = 0usize;
    for (pname, prop) in &props {
        for (sname, sel) in &selectors {
            // A 32-sided cylinder has no edges matching the vertical selector.
            if *pname == "cyl32" && *sname == "vertical" && sel.select(prop).is_empty() {
                continue;
            }
            for segs in 1..=3 {
                let mesh = bevel_edges(prop, sel, 0.05, segs, 10)
                    .unwrap_or_else(|err| panic!("{pname} {sname} segs={segs}: {err}"));
                let inv = MeshInvariants::compute(&mesh);
                assert!(
                    inv.is_valid_solid(),
                    "{pname} {sname} segs={segs}: not a clean solid"
                );
                let label = format!("{pname} | bevel({sname}, 0.05, segs={segs})");

                let stl = stl_tris(&export_mesh_bytes(&mesh, "stl").expect("export stl"));
                let obj = obj_tris(&export_mesh_bytes(&mesh, "obj").expect("export obj"));
                let tmf = threemf_tris(&export_mesh_bytes(&mesh, "3mf").expect("export 3mf"));
                let glb = glb_tris(&export_mesh_bytes(&mesh, "glb").expect("export glb"));
                assert_eq!(stl, inv.tris, "{label}: STL triangles");
                assert_eq!(obj, inv.tris, "{label}: OBJ fan triangles");
                assert_eq!(tmf, inv.tris, "{label}: 3MF triangles");
                assert_eq!(glb, inv.tris, "{label}: GLB triangles");
                checked += 1;
            }
        }
    }
    assert!(checked >= 69, "only {checked} bevel cases ran");
}

#[test]
fn bevel_growth_follows_the_selected_edges_on_a_box() {
    // The vertical prism path adds four strips. With all edges selected, the six
    // original quads, twelve strips and eight corner patches each contribute triangles.
    let b = make_box(2.0, 2.0, 2.0, 1);
    let tris = |sel: &EdgeSelector, segs| {
        MeshInvariants::compute(&bevel_edges(&b, sel, 0.05, segs, 10).expect("bevel box")).tris
    };
    assert_eq!(MeshInvariants::compute(&b).tris, 12);
    for segs in 1..=3 {
        assert_eq!(
            tris(&EdgeSelector::Vertical, segs),
            12 + 16 * segs,
            "vertical segs={segs}"
        );
        assert_eq!(
            tris(&EdgeSelector::All, segs),
            12 + 24 * segs + 8 * segs * segs,
            "all segs={segs}"
        );
    }
}
