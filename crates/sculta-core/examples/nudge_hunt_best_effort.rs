//! Targeted search for the `BestEffort` branch (every nudge still leaves bad edges, one leaves
//! fewer than the exact pass): coincident and near-coincident curved surfaces.
//!
//!     cargo run --release -p sculta-core --example nudge_hunt_best_effort
use sculta_core::boolean::{boolean_op, with_tool_nudge_report, BoolOp, ToolNudgeKind};
use sculta_core::math::Vec3;
use sculta_core::primitives::{make_cone, make_cylinder, make_sphere};
use sculta_core::PolyMesh;
use std::collections::BTreeMap;

fn shape(kind: usize, segs: usize, tag: u32) -> PolyMesh {
    match kind {
        0 => make_cylinder(1.0, 2.0, segs, tag),
        1 => make_sphere(1.0, segs, segs / 2, tag),
        _ => make_cone(1.0, 0.25, 2.0, segs, tag),
    }
}

fn main() {
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut n = 0usize;
    for kind in 0..3 {
        for &sa in &[12usize, 32, 64] {
            let a = shape(kind, sa, 1);
            for &sb in &[12usize, 13, 31, 32, 48, 64] {
                for &rz in &[0.0, 1e-7, 1e-4, 0.5, 180.0 / sb as f64] {
                    for &(dx, dz) in &[
                        (0.0, 0.0),
                        (1e-9, 0.0),
                        (0.0, 1e-9),
                        (1e-6, 1e-6),
                        (0.0, 1.0),
                        (2.0, 0.0),
                        (1.0, 0.0),
                    ] {
                        for op in [BoolOp::Union, BoolOp::Difference, BoolOp::Intersect] {
                            let mut b = shape(kind, sb, 2);
                            if rz != 0.0 {
                                b.rotate_deg(0.0, 0.0, rz);
                            }
                            b.translate(Vec3::new(dx, 0.0, dz));
                            n += 1;
                            let label = format!("kind={kind} sa={sa} sb={sb} rz={rz} d=({dx},{dz}) op={op:?}");
                            match with_tool_nudge_report(|| boolean_op(&a, &b, op, None, 3)) {
                                Ok((_, rep)) if rep.is_empty() => *tally.entry("exact".into()).or_default() += 1,
                                Ok((_, rep)) => {
                                    for e in &rep {
                                        *tally.entry(format!("{:?}", e.kind)).or_default() += 1;
                                        if e.kind == ToolNudgeKind::BestEffort {
                                            println!("BEST_EFFORT {label} displacement={:?}", e.displacement);
                                        }
                                    }
                                }
                                Err(_) => *tally.entry("error".into()).or_default() += 1,
                            }
                        }
                    }
                }
            }
        }
    }
    println!("cases {n}");
    for (k, v) in &tally {
        println!("{k:>22} {v}");
    }
}
