//! Sweep contact and near-contact Booleans and tally which perturbation branch, if any, produced
//! each result. Not a test: a search for deterministic fixtures per `ToolNudgeKind` and a check
//! that no result in the sweep is approximate without a report.
//!
//!     cargo run --release -p sculta-core --example nudge_sweep
use sculta_core::boolean::{boolean_op, with_tool_nudge_report, BoolOp, ToolNudgeKind};
use sculta_core::math::Vec3;
use sculta_core::primitives::{make_box, make_cylinder};
use sculta_core::PolyMesh;
use std::collections::BTreeMap;

fn tool(kind: usize, s: f64) -> PolyMesh {
    match kind {
        0 => make_box(1.0 * s, 1.0 * s, 1.0 * s, 2),
        1 => make_box(2.0 * s, 2.0 * s, 2.0 * s, 2),
        2 => make_cylinder(1.0 * s, 2.0 * s, 64, 2),
        3 => make_cylinder(1.0 * s, 1.0 * s, 4, 2),
        4 => sculta_core::primitives::make_sphere(0.5 * s, 16, 8, 2),
        _ => sculta_core::primitives::make_cone(0.5 * s, 0.0, 1.0 * s, 24, 2),
    }
}

/// Exact volume of the Boolean of two axis-aligned boxes (centered boxes, given half sizes and centers).
fn box_bool_volume(ha: f64, hb: f64, cb: Vec3, op: BoolOp) -> f64 {
    let ov = |c: f64| ((ha).min(c + hb) - (-ha).max(c - hb)).max(0.0);
    let o = ov(cb.x) * ov(cb.y) * ov(cb.z);
    let (va, vb) = ((2.0 * ha).powi(3), (2.0 * hb).powi(3));
    match op {
        BoolOp::Union => va + vb - o,
        BoolOp::Difference => va - o,
        BoolOp::Intersect => o,
    }
}

fn main() {
    let mut audit: BTreeMap<String, usize> = BTreeMap::new();
    let mut audit_first: BTreeMap<String, String> = BTreeMap::new();
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut first: BTreeMap<String, String> = BTreeMap::new();
    let mut silent_suspect = 0usize;
    let mut n = 0usize;
    for &s in &[1e-3, 1.0, 1e3] {
        for base in 0..4 {
            let a = if base == 0 {
                make_box(2.0 * s, 2.0 * s, 2.0 * s, 1)
            } else if base == 2 {
                make_cylinder(1.0 * s, 2.0 * s, 64, 1)
            } else if base == 3 {
                sculta_core::primitives::make_sphere(1.0 * s, 32, 16, 1)
            } else {
                let mut bx = make_box(4.0 * s, 4.0 * s, 1.0 * s, 1);
                let hole = make_box(2.0 * s, 2.0 * s, 2.0 * s, 1);
                with_tool_nudge_report(|| boolean_op(&bx, &hole, BoolOp::Difference, None, 1))
                    .map(|(m, _)| {
                        bx = m;
                    })
                    .ok();
                bx
            };
            for tk in 0..6 {
                // contact positions: corner, edge, face, and hair-offsets around each
                for &(px, py, pz) in &[
                    (1.5, 1.5, 1.5),
                    (1.5, 1.5, 0.0),
                    (1.5, 0.0, 0.0),
                    (2.0, 0.0, 0.0),
                    (1.0, 1.0, 1.0),
                    (0.0, 0.0, 0.0),
                    (0.5, 0.5, 0.5),
                    (1.0, 0.0, 0.0),
                ] {
                    for &hair in &[0.0, 1e-9, -1e-9, 1e-6, -1e-6] {
                        for &rz in &[0.0, 1e-7, 45.0, 17.0] {
                            for op in [BoolOp::Union, BoolOp::Difference, BoolOp::Intersect] {
                                let mut b = tool(tk, s);
                                if rz != 0.0 {
                                    b.rotate_deg(0.0, 0.0, rz);
                                }
                                b.translate(Vec3::new((px + hair) * s, py * s, pz * s));
                                n += 1;
                                let label = format!(
                                    "s={s:e} base={base} tool={tk} at=({px},{py},{pz}) hair={hair:e} rz={rz} op={op:?}"
                                );
                                let r = with_tool_nudge_report(|| boolean_op(&a, &b, op, None, 3));
                                if base == 0 && tk <= 1 && rz == 0.0 {
                                    let hb = if tk == 0 { 0.5 * s } else { s };
                                    let exp = box_bool_volume(s, hb, Vec3::new((px + hair) * s, py * s, pz * s), op);
                                    let scale = (8.0 * s * s * s).max(1e-300);
                                    let key = match &r {
                                        Ok((m, rep)) => {
                                            let v = m.signed_volume().abs();
                                            let right = (v - exp).abs() <= 1e-9 * scale;
                                            format!(
                                                "{}_{}",
                                                if right { "right" } else { "WRONG" },
                                                if rep.is_empty() { "unreported" } else { "reported" }
                                            )
                                        }
                                        Err(e) if e.contains("SCULTA_BOOLEAN_APPROXIMATE") => "refused_approx".into(),
                                        Err(_) => "refused_other".into(),
                                    };
                                    *audit.entry(key.clone()).or_default() += 1;
                                    if key == "WRONG_unreported" {
                                        if let Ok((m, _)) = &r {
                                            let v = m.signed_volume().abs();
                                            println!("WU s={s:e} tool={tk} at=({px},{py},{pz}) hair={hair:e} op={op:?} rel={:.2e}", (v - exp).abs() / scale);
                                        }
                                    }
                                    if let Ok((m, rep)) = &r {
                                        audit_first.entry(key).or_insert_with(|| {
                                            format!(
                                                "{label} got {:.12e} expected {:.12e} kinds {:?}",
                                                m.signed_volume().abs(),
                                                exp,
                                                rep.iter().map(|e| e.kind).collect::<Vec<_>>()
                                            )
                                        });
                                    }
                                }
                                match r {
                                    Ok((_, rep)) if rep.is_empty() => {
                                        *tally.entry("exact".into()).or_default() += 1;
                                    }
                                    Ok((_, rep)) => {
                                        for e in &rep {
                                            let k = format!("{:?}", e.kind);
                                            *tally.entry(k.clone()).or_default() += 1;
                                            first.entry(k).or_insert_with(|| label.clone());
                                            if e.displacement.is_none() {
                                                silent_suspect += 1;
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let k = if e.contains("SCULTA_BOOLEAN_APPROXIMATE") {
                                            "ERR_approx".to_string()
                                        } else {
                                            "error".to_string()
                                        };
                                        *tally.entry(k.clone()).or_default() += 1;
                                        first.entry(k).or_insert_with(|| {
                                            format!("{label} :: {}", e.chars().take(120).collect::<String>())
                                        });
                                    }
                                }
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
    for (k, v) in &first {
        println!("first {k}: {v}");
    }
    println!("reports without a finite displacement: {silent_suspect}");
    println!("-- audit, axis-aligned box/box (volume checked against the exact value, rel 1e-9 of 8 s^3):");
    for (k, v) in &audit {
        println!("{k:>22} {v}");
    }
    for (k, v) in &audit_first {
        println!("first {k}: {v}");
    }
    let _ = ToolNudgeKind::Global;
}
