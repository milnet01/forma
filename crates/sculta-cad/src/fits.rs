//! ISO 286-1 / ISO 286-2 hole & shaft tolerance and fit calculator.
//!
//! Computes exact upper/lower deviations (in micrometres and millimetres) and classifies mating
//! fits (`Clearance`, `Transition`, `Interference`) for common engineering fits such as
//! `H7/g6`, `H7/h6`, `H7/js6`, `H7/k6`, `H7/n6`, `H7/p6`, `H8/f7`, and `H9/d9`.

use crate::{CadError, Result};
use serde::Serialize;

/// Tolerance band for one feature (hole or shaft).
#[derive(Debug, Clone, Serialize)]
pub struct ToleranceBand {
    pub symbol: String,
    pub is_hole: bool,
    pub it_grade: u8,
    pub lower_um: f64,
    pub upper_um: f64,
    pub min_mm: f64,
    pub max_mm: f64,
}

/// Mechanical fit classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FitClass {
    Clearance,
    Transition,
    Interference,
}

/// Complete ISO 286 mating-fit analysis.
#[derive(Debug, Clone, Serialize)]
pub struct IsoFitResult {
    pub nominal_mm: f64,
    pub fit_designation: String,
    pub hole: ToleranceBand,
    pub shaft: ToleranceBand,
    pub min_clearance_um: f64,
    pub max_clearance_um: f64,
    pub fit_class: FitClass,
}

/// Compute an ISO 286 hole/shaft fit for `nominal_mm` (supported range `1.0..=500.0` mm),
/// e.g. `compute_iso_fit(10.0, "H7", "g6")`.
pub fn compute_iso_fit(
    nominal_mm: f64,
    hole_class: &str,
    shaft_class: &str,
) -> Result<IsoFitResult> {
    if !nominal_mm.is_finite() || !(1.0..=500.0).contains(&nominal_mm) {
        return Err(CadError::InvalidFit(format!(
            "nominal_mm must be in 1.0..=500.0 mm (got {nominal_mm})"
        )));
    }
    let hole = parse_and_eval_band(nominal_mm, hole_class, true)?;
    let shaft = parse_and_eval_band(nominal_mm, shaft_class, false)?;

    let min_clearance_um = hole.lower_um - shaft.upper_um;
    let max_clearance_um = hole.upper_um - shaft.lower_um;
    let fit_class = if min_clearance_um >= 0.0 {
        FitClass::Clearance
    } else if max_clearance_um <= 0.0 {
        FitClass::Interference
    } else {
        FitClass::Transition
    };

    Ok(IsoFitResult {
        nominal_mm,
        fit_designation: format!("{}/{}", hole.symbol, shaft.symbol),
        hole,
        shaft,
        min_clearance_um: round1(min_clearance_um),
        max_clearance_um: round1(max_clearance_um),
        fit_class,
    })
}

fn parse_and_eval_band(nominal_mm: f64, spec: &str, expect_hole: bool) -> Result<ToleranceBand> {
    let s = spec.trim();
    let split_idx = s
        .find(|c: char| c.is_ascii_digit())
        .ok_or_else(|| CadError::InvalidFit(format!("missing IT grade in '{spec}'")))?;
    let letters = &s[..split_idx];
    let grade: u8 = s[split_idx..]
        .parse()
        .map_err(|_| CadError::InvalidFit(format!("invalid IT grade in '{spec}'")))?;
    if !(5..=11).contains(&grade) {
        return Err(CadError::InvalidFit(format!(
            "unsupported IT grade IT{grade} (supported: IT5..=IT11)"
        )));
    }
    let is_hole = letters.chars().all(|c| c.is_ascii_uppercase());
    let is_shaft = letters.chars().all(|c| c.is_ascii_lowercase());
    if expect_hole && !is_hole {
        return Err(CadError::InvalidFit(format!(
            "hole class '{spec}' must use uppercase fundamental deviation (e.g. H7)"
        )));
    }
    if !expect_hole && !is_shaft {
        return Err(CadError::InvalidFit(format!(
            "shaft class '{spec}' must use lowercase fundamental deviation (e.g. g6)"
        )));
    }

    let it_um = iso_it_width_um(nominal_mm, grade);
    let d_geom = iso_step_geom_mean(nominal_mm);

    let (lower_um, upper_um) = if is_hole {
        match letters {
            "H" => (0.0, it_um),
            "JS" => (-0.5 * it_um, 0.5 * it_um),
            "G" => {
                let ei = (2.5 * d_geom.powf(0.34)).round();
                (ei, ei + it_um)
            }
            "F" => {
                let ei = (5.5 * d_geom.powf(0.41)).round();
                (ei, ei + it_um)
            }
            "K" => {
                let es = 0.0;
                (es - it_um, es)
            }
            other => {
                return Err(CadError::InvalidFit(format!(
                    "unsupported hole deviation '{other}' (supported: H, JS, G, F, K)"
                )));
            }
        }
    } else {
        match letters {
            "h" => (-it_um, 0.0),
            "js" => (-0.5 * it_um, 0.5 * it_um),
            "g" => {
                let es = -(2.5 * d_geom.powf(0.34)).round();
                (es - it_um, es)
            }
            "f" => {
                let es = -(5.5 * d_geom.powf(0.41)).round();
                (es - it_um, es)
            }
            "e" => {
                let es = -(11.0 * d_geom.powf(0.41)).round();
                (es - it_um, es)
            }
            "d" => {
                let es = -(16.0 * d_geom.powf(0.44)).round();
                (es - it_um, es)
            }
            "k" => {
                let ei = (0.6 * d_geom.cbrt()).round().max(1.0);
                (ei, ei + it_um)
            }
            "m" => {
                let ei = (2.8 * d_geom.cbrt()).round();
                (ei, ei + it_um)
            }
            "n" => {
                let ei = (5.0 * d_geom.powf(0.34)).round();
                (ei, ei + it_um)
            }
            "p" => {
                let ei = (iso_it_width_um(nominal_mm, 7) + 1.0)
                    .max((5.6 * d_geom.powf(0.41)).round());
                (ei, ei + it_um)
            }
            "s" => {
                let ei = (iso_it_width_um(nominal_mm, 7) + 0.4 * d_geom).round();
                (ei, ei + it_um)
            }
            other => {
                return Err(CadError::InvalidFit(format!(
                    "unsupported shaft deviation '{other}' (supported: d, e, f, g, h, js, k, m, n, p, s)"
                )));
            }
        }
    };

    Ok(ToleranceBand {
        symbol: format!("{letters}{grade}"),
        is_hole,
        it_grade: grade,
        lower_um: round1(lower_um),
        upper_um: round1(upper_um),
        min_mm: nominal_mm + lower_um * 1e-3,
        max_mm: nominal_mm + upper_um * 1e-3,
    })
}

/// ISO 286 nominal diameter step geometric mean `D = sqrt(D1 * D2)` (mm).
fn iso_step_geom_mean(d: f64) -> f64 {
    const STEPS: [(f64, f64); 13] = [
        (1.0, 3.0),
        (3.0, 6.0),
        (6.0, 10.0),
        (10.0, 18.0),
        (18.0, 30.0),
        (30.0, 50.0),
        (50.0, 80.0),
        (80.0, 120.0),
        (120.0, 180.0),
        (180.0, 250.0),
        (250.0, 315.0),
        (315.0, 400.0),
        (400.0, 500.0),
    ];
    for (lo, hi) in STEPS {
        if d <= hi {
            return (lo * hi).sqrt();
        }
    }
    (400.0 * 500.0_f64).sqrt()
}

/// ISO 286 standard tolerance width `IT_n` in micrometres (`i = 0.45 * D^(1/3) + 0.001 * D`).
fn iso_it_width_um(nominal_mm: f64, grade: u8) -> f64 {
    let d = iso_step_geom_mean(nominal_mm);
    let i = 0.45 * d.cbrt() + 0.001 * d;
    let factor = match grade {
        5 => 7.0,
        6 => 10.0,
        7 => 16.0,
        8 => 25.0,
        9 => 40.0,
        10 => 64.0,
        11 => 100.0,
        _ => 16.0,
    };
    (factor * i).round()
}

#[inline]
fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Standard ISO metric fastener hardware specification (ISO 273 clearance holes,
/// DIN 912 / ISO 4762 socket-head cap screw counterbores, and ISO 4032 hex nut pockets).
#[derive(Debug, Clone, Copy, Serialize)]
pub struct MetricFastenerSpec {
    pub size: &'static str,
    pub nominal_mm: f64,
    pub pitch_mm: f64,
    pub tap_drill_mm: f64,
    pub clearance_close_mm: f64,
    pub clearance_normal_mm: f64,
    pub clearance_loose_mm: f64,
    pub shcs_head_dia_mm: f64,
    pub shcs_counterbore_dia_mm: f64,
    pub shcs_counterbore_depth_mm: f64,
    pub hex_nut_across_flats_mm: f64,
    pub hex_nut_thickness_mm: f64,
}

const METRIC_FASTENERS: &[MetricFastenerSpec] = &[
    MetricFastenerSpec {
        size: "M2",
        nominal_mm: 2.0,
        pitch_mm: 0.4,
        tap_drill_mm: 1.6,
        clearance_close_mm: 2.2,
        clearance_normal_mm: 2.4,
        clearance_loose_mm: 2.6,
        shcs_head_dia_mm: 3.8,
        shcs_counterbore_dia_mm: 4.3,
        shcs_counterbore_depth_mm: 2.2,
        hex_nut_across_flats_mm: 4.0,
        hex_nut_thickness_mm: 1.6,
    },
    MetricFastenerSpec {
        size: "M2.5",
        nominal_mm: 2.5,
        pitch_mm: 0.45,
        tap_drill_mm: 2.05,
        clearance_close_mm: 2.7,
        clearance_normal_mm: 2.9,
        clearance_loose_mm: 3.1,
        shcs_head_dia_mm: 4.5,
        shcs_counterbore_dia_mm: 5.0,
        shcs_counterbore_depth_mm: 2.7,
        hex_nut_across_flats_mm: 5.0,
        hex_nut_thickness_mm: 2.0,
    },
    MetricFastenerSpec {
        size: "M3",
        nominal_mm: 3.0,
        pitch_mm: 0.5,
        tap_drill_mm: 2.5,
        clearance_close_mm: 3.2,
        clearance_normal_mm: 3.4,
        clearance_loose_mm: 3.6,
        shcs_head_dia_mm: 5.5,
        shcs_counterbore_dia_mm: 6.0,
        shcs_counterbore_depth_mm: 3.2,
        hex_nut_across_flats_mm: 5.5,
        hex_nut_thickness_mm: 2.4,
    },
    MetricFastenerSpec {
        size: "M4",
        nominal_mm: 4.0,
        pitch_mm: 0.7,
        tap_drill_mm: 3.3,
        clearance_close_mm: 4.3,
        clearance_normal_mm: 4.5,
        clearance_loose_mm: 4.8,
        shcs_head_dia_mm: 7.0,
        shcs_counterbore_dia_mm: 7.6,
        shcs_counterbore_depth_mm: 4.3,
        hex_nut_across_flats_mm: 7.0,
        hex_nut_thickness_mm: 3.2,
    },
    MetricFastenerSpec {
        size: "M5",
        nominal_mm: 5.0,
        pitch_mm: 0.8,
        tap_drill_mm: 4.2,
        clearance_close_mm: 5.3,
        clearance_normal_mm: 5.5,
        clearance_loose_mm: 5.8,
        shcs_head_dia_mm: 8.5,
        shcs_counterbore_dia_mm: 9.2,
        shcs_counterbore_depth_mm: 5.3,
        hex_nut_across_flats_mm: 8.0,
        hex_nut_thickness_mm: 4.0,
    },
    MetricFastenerSpec {
        size: "M6",
        nominal_mm: 6.0,
        pitch_mm: 1.0,
        tap_drill_mm: 5.0,
        clearance_close_mm: 6.4,
        clearance_normal_mm: 6.6,
        clearance_loose_mm: 7.0,
        shcs_head_dia_mm: 10.0,
        shcs_counterbore_dia_mm: 11.0,
        shcs_counterbore_depth_mm: 6.4,
        hex_nut_across_flats_mm: 10.0,
        hex_nut_thickness_mm: 5.0,
    },
    MetricFastenerSpec {
        size: "M8",
        nominal_mm: 8.0,
        pitch_mm: 1.25,
        tap_drill_mm: 6.8,
        clearance_close_mm: 8.4,
        clearance_normal_mm: 9.0,
        clearance_loose_mm: 10.0,
        shcs_head_dia_mm: 13.0,
        shcs_counterbore_dia_mm: 14.5,
        shcs_counterbore_depth_mm: 8.4,
        hex_nut_across_flats_mm: 13.0,
        hex_nut_thickness_mm: 6.5,
    },
    MetricFastenerSpec {
        size: "M10",
        nominal_mm: 10.0,
        pitch_mm: 1.5,
        tap_drill_mm: 8.5,
        clearance_close_mm: 10.5,
        clearance_normal_mm: 11.0,
        clearance_loose_mm: 12.0,
        shcs_head_dia_mm: 16.0,
        shcs_counterbore_dia_mm: 17.5,
        shcs_counterbore_depth_mm: 10.5,
        hex_nut_across_flats_mm: 16.0,
        hex_nut_thickness_mm: 8.0,
    },
    MetricFastenerSpec {
        size: "M12",
        nominal_mm: 12.0,
        pitch_mm: 1.75,
        tap_drill_mm: 10.2,
        clearance_close_mm: 13.0,
        clearance_normal_mm: 13.5,
        clearance_loose_mm: 14.5,
        shcs_head_dia_mm: 18.0,
        shcs_counterbore_dia_mm: 20.0,
        shcs_counterbore_depth_mm: 12.5,
        hex_nut_across_flats_mm: 18.0,
        hex_nut_thickness_mm: 10.0,
    },
];

/// Return all built-in ISO metric fastener hardware specs (`M2`..`M12`).
pub fn list_metric_fasteners() -> &'static [MetricFastenerSpec] {
    METRIC_FASTENERS
}

/// Look up an ISO metric fastener spec by size (e.g., `"M3"`, `"m6"`, `"M2.5"`).
pub fn lookup_metric_fastener(size: &str) -> Result<&'static MetricFastenerSpec> {
    let norm = size.trim().to_ascii_uppercase();
    METRIC_FASTENERS
        .iter()
        .find(|f| f.size == norm)
        .ok_or_else(|| {
            CadError::InvalidFit(format!(
                "unknown metric fastener '{size}' (supported: M2, M2.5, M3, M4, M5, M6, M8, M10, M12)"
            ))
        })
}
