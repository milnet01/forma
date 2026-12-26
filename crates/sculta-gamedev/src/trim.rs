//! CAD Face-Tag Trim-Sheet UV Snapper (`--trim-sheet` / `Uv0Mode::TrimSheet`).
//!
//! Inspired by Insomniac Games' **"Ultimate Trim"** (*Sunset Overdrive* / AAA UE5 environments):
//! automatically snaps planar and beveled faces onto standardized horizontal UV trim strips using
//! Sculta's exact semantic face tags (`bevel`, `chamfer`, `fillet`, `top`, `bottom`, `side`,
//! `front`, `back`, `left`, `right`) and local longest-edge tangent alignment.
//!
//! - `U` tiles cleanly in world meters (`u_scale`) along each face's longest edge (so bevel strips
//!   run continuously along chamfers and bolt strips follow trim edges).
//! - `V` is clamped strictly inside `[strip.v_min + pad, strip.v_max - pad]` so mipmaps never
//!   bleed into neighboring trim bands.

use crate::{GameError, Result};
use sculta_core::math::Vec3;
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A single horizontal trim band in normalized `[0, 1]` V-space.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrimStrip {
    pub name: String,
    /// Lower V bound in `[0.0, 1.0)`.
    pub v_min: f64,
    /// Upper V bound in `(0.0, 1.0]`.
    pub v_max: f64,
    /// World meters mapped to `1.0` U unit along the strip length.
    #[serde(default = "default_u_scale")]
    pub u_scale: f64,
    /// Sculta face tags that route directly to this strip (case-insensitive substring match).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional material-name substrings that prefer this strip.
    #[serde(default)]
    pub materials: Vec<String>,
    /// Optional maximum minor face extent (meters) for routing untagged narrow strips/bevels.
    #[serde(default)]
    pub max_width_m: Option<f64>,
}

const fn default_u_scale() -> f64 {
    1.0
}

/// Complete horizontal trim-sheet layout specification (loadable from JSON or built-in preset).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrimSheetLayout {
    pub name: String,
    /// Relative V inset padding inside each strip to prevent mipmap bleed (default `0.04`).
    #[serde(default = "default_v_pad_frac")]
    pub v_pad_frac: f64,
    pub strips: Vec<TrimStrip>,
}

const fn default_v_pad_frac() -> f64 {
    0.04
}

impl TrimSheetLayout {
    /// Built-in 6-strip Insomniac "Ultimate Trim" inspired layout tailored to Sculta CAD tags.
    #[must_use]
    pub fn ultimate_preset() -> Self {
        Self {
            name: "ultimate".into(),
            v_pad_frac: 0.05,
            strips: vec![
                TrimStrip {
                    name: "bevel_45".into(),
                    v_min: 0.00,
                    v_max: 0.125,
                    u_scale: 1.0,
                    tags: vec!["bevel".into(), "chamfer".into(), "fillet".into()],
                    materials: Vec::new(),
                    max_width_m: Some(0.14),
                },
                TrimStrip {
                    name: "narrow_trim".into(),
                    v_min: 0.125,
                    v_max: 0.25,
                    u_scale: 1.0,
                    tags: vec!["trim".into(), "rim".into(), "lip".into()],
                    materials: vec!["brass".into(), "trim".into(), "accent".into()],
                    max_width_m: Some(0.30),
                },
                TrimStrip {
                    name: "panel_top".into(),
                    v_min: 0.25,
                    v_max: 0.50,
                    u_scale: 2.0,
                    tags: vec!["top".into(), "cap".into(), "roof".into()],
                    materials: Vec::new(),
                    max_width_m: None,
                },
                TrimStrip {
                    name: "panel_side".into(),
                    v_min: 0.50,
                    v_max: 0.75,
                    u_scale: 2.0,
                    tags: vec![
                        "side".into(),
                        "front".into(),
                        "back".into(),
                        "left".into(),
                        "right".into(),
                    ],
                    materials: Vec::new(),
                    max_width_m: None,
                },
                TrimStrip {
                    name: "panel_bottom".into(),
                    v_min: 0.75,
                    v_max: 0.875,
                    u_scale: 2.0,
                    tags: vec!["bottom".into(), "base".into(), "floor".into()],
                    materials: vec!["base".into(), "dark".into()],
                    max_width_m: None,
                },
                TrimStrip {
                    name: "panel_general".into(),
                    v_min: 0.875,
                    v_max: 1.00,
                    u_scale: 2.0,
                    tags: Vec::new(),
                    materials: Vec::new(),
                    max_width_m: None,
                },
            ],
        }
    }

    /// Parse a custom trim-sheet layout from JSON and validate strip bounds.
    pub fn from_json_str(raw: &str) -> Result<Self> {
        let layout: Self = serde_json::from_str(raw)
            .map_err(|e| GameError::InvalidOption(format!("invalid trim-sheet JSON: {e}")))?;
        layout.validate()?;
        Ok(layout)
    }

    /// Validate that every strip has finite `[v_min, v_max]` inside `[0, 1]` with `v_min < v_max`.
    pub fn validate(&self) -> Result<()> {
        if self.strips.is_empty() {
            return Err(GameError::InvalidOption(
                "trim-sheet layout must contain at least one strip".into(),
            ));
        }
        for s in &self.strips {
            if !s.v_min.is_finite()
                || !s.v_max.is_finite()
                || s.v_min < 0.0
                || s.v_max > 1.0
                || s.v_min >= s.v_max
            {
                return Err(GameError::InvalidOption(format!(
                    "invalid trim strip '{}' V range [{}, {}]",
                    s.name, s.v_min, s.v_max
                )));
            }
            if !s.u_scale.is_finite() || s.u_scale <= 1e-6 {
                return Err(GameError::InvalidOption(format!(
                    "invalid trim strip '{}' u_scale {}",
                    s.name, s.u_scale
                )));
            }
        }
        Ok(())
    }
}

/// Summary of how faces were distributed across trim strips.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrimSheetReport {
    pub layout_name: String,
    pub strip_counts: BTreeMap<String, usize>,
    pub tagged_faces_matched: usize,
    pub total_faces: usize,
}

/// Compute a face's local 2D tangent frame `(T, B)` aligned with its longest edge so horizontal
/// trim strips always run along the natural length of chamfers and panels.
fn longest_edge_frame(mesh: &PolyMesh, fi: usize, normal: Vec3) -> (Vec3, Vec3) {
    let verts = &mesh.faces[fi].verts;
    let n = verts.len();
    let mut best_dir = Vec3::ZERO;
    let mut best_len_sq = 0.0_f64;
    for k in 0..n {
        let a = mesh.verts[verts[k]];
        let b = mesh.verts[verts[(k + 1) % n]];
        let e = b - a;
        let l2 = e.len_sq();
        if l2 > best_len_sq {
            best_len_sq = l2;
            best_dir = e;
        }
    }
    let t = if best_len_sq > 1e-18 {
        let proj = best_dir - normal * normal.dot(best_dir);
        if proj.len_sq() > 1e-18 {
            proj.normalized()
        } else {
            let up = if normal.z.abs() < 0.9 {
                Vec3::Z
            } else {
                Vec3::X
            };
            up.cross(normal).normalized()
        }
    } else {
        let up = if normal.z.abs() < 0.9 {
            Vec3::Z
        } else {
            Vec3::X
        };
        up.cross(normal).normalized()
    };
    let b = normal.cross(t).normalized();
    (t, b)
}

/// Select the best matching `TrimStrip` index for face `fi`, returning `(strip_idx, matched_by_tag)`.
fn select_strip(
    mesh: &PolyMesh,
    fi: usize,
    minor_extent: f64,
    layout: &TrimSheetLayout,
) -> (usize, bool) {
    let f = &mesh.faces[fi];
    let mat_low = mesh
        .materials
        .get(f.mat_id as usize)
        .map(|m| m.name.to_ascii_lowercase())
        .unwrap_or_default();

    // 1. Highest priority: explicit Sculta semantic face tag match (bevel, top, side, bottom, etc.)
    for tag in &f.tags {
        let t_low = tag.to_ascii_lowercase();
        for (si, strip) in layout.strips.iter().enumerate() {
            if strip
                .tags
                .iter()
                .any(|st| t_low.contains(&st.to_ascii_lowercase()))
            {
                return (si, true);
            }
        }
    }

    // 2. Material-name match (e.g. "brass", "trim", "base_dark")
    if !mat_low.is_empty() {
        for (si, strip) in layout.strips.iter().enumerate() {
            if strip
                .materials
                .iter()
                .any(|sm| mat_low.contains(&sm.to_ascii_lowercase()))
            {
                return (si, false);
            }
        }
    }

    // 3. Narrow-width geometric heuristic (routes untagged thin chamfers onto bevel/narrow strips)
    for (si, strip) in layout.strips.iter().enumerate() {
        if let Some(max_w) = strip.max_width_m {
            if minor_extent <= max_w {
                return (si, false);
            }
        }
    }

    // 4. Fallback to the last (general panel) strip
    (layout.strips.len().saturating_sub(1), false)
}

/// Project every face of `mesh` onto horizontal strips of `layout`, returning `(face_uv0, report)`.
#[must_use]
pub fn project_trim_sheet_uv0(
    mesh: &PolyMesh,
    layout: &TrimSheetLayout,
) -> (Vec<Vec<[f32; 2]>>, TrimSheetReport) {
    let mut strip_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut tagged_matched = 0usize;
    let pad_frac = layout.v_pad_frac.clamp(0.0, 0.25);

    let mut face_uv0 = Vec::with_capacity(mesh.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.verts.is_empty() {
            face_uv0.push(Vec::new());
            continue;
        }
        let normal = mesh.face_normal(fi);
        let (t, b) = longest_edge_frame(mesh, fi, normal);

        // Compute face's 2D extents in (T, B) space
        let p0 = mesh.verts[f.verts[0]];
        let mut us = Vec::with_capacity(f.verts.len());
        let mut vs = Vec::with_capacity(f.verts.len());
        let mut min_u = f64::INFINITY;
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for &vi in &f.verts {
            let d = mesh.verts[vi] - p0;
            let u = d.dot(t);
            let v = d.dot(b);
            min_u = min_u.min(u);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
            us.push(u);
            vs.push(v);
        }
        let span_v = (max_v - min_v).max(1e-9);

        let (si, by_tag) = select_strip(mesh, fi, span_v, layout);
        if by_tag {
            tagged_matched += 1;
        }
        let strip = &layout.strips[si];
        *strip_counts.entry(strip.name.clone()).or_insert(0) += 1;

        let band_h = strip.v_max - strip.v_min;
        let v_lo = strip.v_min + band_h * pad_frac;
        let v_hi = strip.v_max - band_h * pad_frac;
        let inv_u = 1.0 / strip.u_scale.max(1e-6);

        let mut corners = Vec::with_capacity(f.verts.len());
        for k in 0..f.verts.len() {
            let u_norm = (us[k] - min_u) * inv_u;
            let v_frac = ((vs[k] - min_v) / span_v).clamp(0.0, 1.0);
            // glTF's V runs down the picture, so the face's top goes to the strip's v_min side.
            let v_norm = v_hi - v_frac * (v_hi - v_lo);
            corners.push([u_norm as f32, v_norm as f32]);
        }
        face_uv0.push(corners);
    }

    let report = TrimSheetReport {
        layout_name: layout.name.clone(),
        strip_counts,
        tagged_faces_matched: tagged_matched,
        total_faces: mesh.faces.len(),
    };
    (face_uv0, report)
}
