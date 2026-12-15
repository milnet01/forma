//! Icosphere primitive: subdivision counts, closed-manifold invariants, radius, determinism.

use sculta_core::invariants::MeshInvariants;
use sculta_core::primitives::{icosphere_face_count, make_icosphere, MAX_ICOSPHERE_SUBDIV};

#[test]
fn icosphere_counts_follow_subdivision() {
    // 20 * 4^n faces, 10 * 4^n + 2 vertices, 30 * 4^n edges.
    for subdiv in 0..=MAX_ICOSPHERE_SUBDIV {
        let m = make_icosphere(1.0, subdiv, 1);
        let n4 = 4usize.pow(subdiv as u32);
        assert_eq!(m.faces.len(), 20 * n4, "faces at subdiv {subdiv}");
        assert_eq!(m.verts.len(), 10 * n4 + 2, "verts at subdiv {subdiv}");
        assert_eq!(
            MeshInvariants::compute(&m).edges,
            30 * n4,
            "edges at subdiv {subdiv}"
        );
        assert_eq!(icosphere_face_count(subdiv), 20 * n4);
    }
    // The default level is one subdivision: 42 vertices and 80 triangles.
    let default = make_icosphere(1.0, 1, 1);
    assert_eq!((default.verts.len(), default.faces.len()), (42, 80));
}

#[test]
fn icosphere_is_closed_manifold() {
    for subdiv in 0..=3 {
        let m = make_icosphere(1.0, subdiv, 1);
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight, "subdiv {subdiv} is not watertight");
        assert!(
            inv.consistent_winding,
            "subdiv {subdiv} winding is inconsistent"
        );
        assert_eq!(inv.non_manifold_edges, 0, "subdiv {subdiv}");
        assert_eq!(inv.boundary_edges, 0, "subdiv {subdiv}");
        assert_eq!(inv.components, 1, "subdiv {subdiv}");
        assert_eq!(inv.genus, 0, "subdiv {subdiv}");
        assert_eq!(inv.euler, 2, "subdiv {subdiv}");
        assert_eq!(inv.tris, m.faces.len(), "subdiv {subdiv}");
        assert!(
            m.faces.iter().all(|f| f.verts.len() == 3),
            "subdiv {subdiv}"
        );
    }
}

#[test]
fn icosphere_vertices_lie_on_radius() {
    let radius: f64 = 2.5;
    let sphere_volume = 4.0 / 3.0 * std::f64::consts::PI * radius.powi(3);
    let mut last_volume = 0.0;
    for subdiv in 0..=4 {
        let m = make_icosphere(radius, subdiv, 1);
        for v in &m.verts {
            assert!(
                (v.len() - radius).abs() < 1e-12,
                "vertex {v:?} is off the radius at subdiv {subdiv}"
            );
        }
        let inv = MeshInvariants::compute(&m);
        assert!(
            inv.volume > last_volume,
            "volume must grow with subdivision (subdiv {subdiv})"
        );
        assert!(
            inv.volume < sphere_volume,
            "inscribed polyhedron cannot exceed the sphere volume (subdiv {subdiv})"
        );
        last_volume = inv.volume;
    }
    assert!(last_volume > 0.9 * sphere_volume);
}

#[test]
fn icosphere_is_deterministic() {
    let a = make_icosphere(1.3, 2, 1);
    let b = make_icosphere(1.3, 2, 1);
    assert_eq!(a.verts, b.verts);
    assert_eq!(a.faces.len(), b.faces.len());
    for (fa, fb) in a.faces.iter().zip(&b.faces) {
        assert_eq!(fa.verts, fb.verts);
    }
}

#[test]
fn icosphere_validates_radius_and_caps_subdiv() {
    assert!(make_icosphere(0.0, 1, 1).faces.is_empty());
    assert!(make_icosphere(f64::NAN, 1, 1).faces.is_empty());
    let capped = make_icosphere(1.0, MAX_ICOSPHERE_SUBDIV + 3, 1);
    assert_eq!(
        capped.faces.len(),
        20 * 4usize.pow(MAX_ICOSPHERE_SUBDIV as u32)
    );
}
