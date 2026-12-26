//! CAD-native material workflows:
//! 1. **1-Draw-Call Color-Palette UV Atlas (`--palette-uv` / `Uv0Mode::Palette`)** — packs all
//!    Sculta `mat(...)` slots into a tiny `64×64` (8×8 swatches of `8×8` texels) display-sRGB
//!    Albedo PNG + Packed ORM (`R=1.0, G=roughness, B=metallic`) PNG and maps every face's `UV0`
//!    to the center of its material swatch. Enables the Synty / KayKit / LowPolyCrate 1-material
//!    indie workflow with **1 draw call** and zero external texture files.
//! 2. **`KHR_materials_variants` Multi-Theme / Finishes (`--variant`)** — encodes multiple named
//!    material themes (`Desert`, `Arctic`, `Rusted`) inside **one `.glb`** with shared geometry
//!    and UVs, natively supported in Three.js, Godot 4, Babylon.js, `<model-viewer>`, and Blender.

use crate::bake::encode_rgb_png;
use crate::{GameError, Result};
use sculta_core::{Material, PolyMesh};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Number of swatches per row/column in the palette grid (`8 × 8 = 64` swatches).
const PALETTE_GRID: usize = 8;
/// Texels per swatch cell (`8 × 8` texels = `64 × 64` total PNG, mipmap-safe center sampling).
const SWATCH_PX: usize = 8;
const PALETTE_RES: usize = PALETTE_GRID * SWATCH_PX;

/// Embedded 1-draw-call palette texture pair + per-face-corner `TEXCOORD_0`.
#[derive(Debug, Clone)]
pub struct PaletteAtlas {
    pub resolution: u32,
    pub swatch_count: usize,
    pub albedo_png: Vec<u8>,
    pub orm_png: Vec<u8>,
    pub face_uv0: Vec<Vec<[f32; 2]>>,
}

/// Compact JSON-serializable summary of a generated palette atlas.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaletteAtlasSummary {
    pub resolution: u32,
    pub swatch_count: usize,
    pub albedo_bytes: usize,
    pub orm_bytes: usize,
}

impl PaletteAtlas {
    #[must_use]
    pub fn summary(&self) -> PaletteAtlasSummary {
        PaletteAtlasSummary {
            resolution: self.resolution,
            swatch_count: self.swatch_count,
            albedo_bytes: self.albedo_png.len(),
            orm_bytes: self.orm_png.len(),
        }
    }
}

/// Pack all deduplicated `PolyMesh::materials` into a `64×64` Albedo + Packed ORM palette PNG pair
/// and assign every face corner's `TEXCOORD_0` to the center of its material's `8×8` swatch cell.
#[must_use]
pub fn build_palette_uv_atlas(mesh: &PolyMesh) -> PaletteAtlas {
    let default_mat = Material::default();
    let mat_count = mesh.materials.len().max(1);
    let capacity = PALETTE_GRID * PALETTE_GRID;
    let swatch_count = mat_count.min(capacity);

    let mut albedo_rgb = vec![200_u8; PALETTE_RES * PALETTE_RES * 3];
    let mut orm_rgb = vec![255_u8; PALETTE_RES * PALETTE_RES * 3];

    let to_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };

    for idx in 0..capacity {
        let m = mesh
            .materials
            .get(idx)
            .or_else(|| mesh.materials.first())
            .unwrap_or(&default_mat);
        let ar = to_u8(m.color[0]);
        let ag = to_u8(m.color[1]);
        let ab = to_u8(m.color[2]);
        let ao_u8 = 255_u8;
        let rough_u8 = to_u8(m.roughness);
        let metal_u8 = to_u8(m.metallic);

        let gx = idx % PALETTE_GRID;
        let gy = idx / PALETTE_GRID;
        let x0 = gx * SWATCH_PX;
        let y0 = gy * SWATCH_PX;
        for dy in 0..SWATCH_PX {
            for dx in 0..SWATCH_PX {
                let p = ((y0 + dy) * PALETTE_RES + (x0 + dx)) * 3;
                albedo_rgb[p] = ar;
                albedo_rgb[p + 1] = ag;
                albedo_rgb[p + 2] = ab;

                orm_rgb[p] = ao_u8;
                orm_rgb[p + 1] = rough_u8;
                orm_rgb[p + 2] = metal_u8;
            }
        }
    }

    let inv_grid = 1.0_f32 / PALETTE_GRID as f32;
    let face_uv0: Vec<Vec<[f32; 2]>> = mesh
        .faces
        .iter()
        .map(|f| {
            let slot = (f.mat_id as usize).min(capacity - 1);
            let gx = slot % PALETTE_GRID;
            let gy = slot / PALETTE_GRID;
            let u = (gx as f32 + 0.5) * inv_grid;
            let v = (gy as f32 + 0.5) * inv_grid;
            vec![[u, v]; f.verts.len()]
        })
        .collect();

    let albedo_png = encode_rgb_png(PALETTE_RES as u32, PALETTE_RES as u32, &albedo_rgb);
    let orm_png = encode_rgb_png(PALETTE_RES as u32, PALETTE_RES as u32, &orm_rgb);

    PaletteAtlas {
        resolution: PALETTE_RES as u32,
        swatch_count,
        albedo_png,
        orm_png,
        face_uv0,
    }
}

/// Property overrides applied to a named Sculta material inside a `KHR_materials_variants` theme.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MaterialOverride {
    /// Display sRGB `[r, g, b]` override (values in `0.0..=1.0`).
    pub color: Option<[f32; 3]>,
    /// Optional linear alpha override (`0.0..=1.0`).
    pub alpha: Option<f32>,
    /// Optional metallic override (`0.0..=1.0`).
    pub metallic: Option<f32>,
    /// Optional roughness override (`0.0..=1.0`).
    pub roughness: Option<f32>,
    /// Optional display sRGB emissive override.
    pub emissive: Option<[f32; 3]>,
}

impl MaterialOverride {
    /// Produce a new `Material` by applying this override onto `base`.
    #[must_use]
    pub fn apply_to(&self, base: &Material, variant_name: &str) -> Material {
        let mut out = base.clone();
        out.name = format!("{}_{}", base.name, variant_name);
        if let Some([r, g, b]) = self.color {
            out.color[0] = r.clamp(0.0, 1.0);
            out.color[1] = g.clamp(0.0, 1.0);
            out.color[2] = b.clamp(0.0, 1.0);
        }
        if let Some(a) = self.alpha {
            out.color[3] = a.clamp(0.0, 1.0);
        }
        if let Some(m) = self.metallic {
            out.metallic = m.clamp(0.0, 1.0);
        }
        if let Some(r) = self.roughness {
            out.roughness = r.clamp(0.0, 1.0);
        }
        if let Some([er, eg, eb]) = self.emissive {
            out.emissive = [er.clamp(0.0, 1.0), eg.clamp(0.0, 1.0), eb.clamp(0.0, 1.0)];
        }
        out
    }
}

/// A named glTF 2.0 `KHR_materials_variants` theme mapping Sculta material names (or `"*"` wildcard)
/// to property overrides.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaterialVariant {
    pub name: String,
    pub overrides: BTreeMap<String, MaterialOverride>,
}

impl MaterialVariant {
    /// Look up the matching override for a Sculta material name (exact match, case-insensitive match,
    /// or `"*"` wildcard fallback).
    #[must_use]
    pub fn override_for(&self, mat_name: &str) -> Option<&MaterialOverride> {
        if let Some(ov) = self.overrides.get(mat_name) {
            return Some(ov);
        }
        let low = mat_name.to_ascii_lowercase();
        for (k, v) in &self.overrides {
            if k.to_ascii_lowercase() == low {
                return Some(v);
            }
        }
        self.overrides.get("*")
    }
}

/// Parse a compact CLI `--variant` specification:
/// `VariantName=mat_a:r,g,b[:metallic:roughness];mat_b:r,g,b`
///
/// Example:
/// `Desert=armor_blue:0.76,0.62,0.40:0.15:0.72;brass:0.48,0.36,0.22`
pub fn parse_variant_spec(spec: &str) -> Result<MaterialVariant> {
    let (raw_name, raw_rules) = spec.split_once('=').ok_or_else(|| {
        GameError::InvalidOption(format!(
            "invalid --variant '{spec}' (expected Name=mat:r,g,b[:metallic:roughness];...)"
        ))
    })?;
    let name = raw_name.trim();
    if name.is_empty() {
        return Err(GameError::InvalidOption(
            "variant name cannot be empty".into(),
        ));
    }

    let mut overrides = BTreeMap::new();
    for entry in raw_rules.split(';').filter(|s| !s.trim().is_empty()) {
        let parts: Vec<&str> = entry.trim().split(':').collect();
        if parts.len() < 2 || parts.len() > 4 {
            return Err(GameError::InvalidOption(format!(
                "invalid variant rule '{entry}' (expected mat:r,g,b[:metallic[:roughness]])"
            )));
        }
        let mat_name = parts[0].trim();
        if mat_name.is_empty() {
            return Err(GameError::InvalidOption(format!(
                "empty material name in variant rule '{entry}'"
            )));
        }
        let rgb: Vec<f32> = parts[1]
            .split(',')
            .map(|c| {
                c.trim().parse::<f32>().map_err(|_| {
                    GameError::InvalidOption(format!("invalid RGB channel '{c}' in '{entry}'"))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if rgb.len() != 3 || rgb.iter().any(|v| !v.is_finite()) {
            return Err(GameError::InvalidOption(format!(
                "expected 3 finite RGB floats in '{entry}'"
            )));
        }
        let metallic = if let Some(ms) = parts.get(2) {
            let v = ms.trim().parse::<f32>().map_err(|_| {
                GameError::InvalidOption(format!("invalid metallic '{ms}' in '{entry}'"))
            })?;
            if !v.is_finite() {
                return Err(GameError::InvalidOption(format!(
                    "non-finite metallic in '{entry}'"
                )));
            }
            Some(v.clamp(0.0, 1.0))
        } else {
            None
        };
        let roughness = if let Some(rs) = parts.get(3) {
            let v = rs.trim().parse::<f32>().map_err(|_| {
                GameError::InvalidOption(format!("invalid roughness '{rs}' in '{entry}'"))
            })?;
            if !v.is_finite() {
                return Err(GameError::InvalidOption(format!(
                    "non-finite roughness in '{entry}'"
                )));
            }
            Some(v.clamp(0.0, 1.0))
        } else {
            None
        };

        overrides.insert(
            mat_name.to_string(),
            MaterialOverride {
                color: Some([
                    rgb[0].clamp(0.0, 1.0),
                    rgb[1].clamp(0.0, 1.0),
                    rgb[2].clamp(0.0, 1.0),
                ]),
                alpha: None,
                metallic,
                roughness,
                emissive: None,
            },
        );
    }

    if overrides.is_empty() {
        return Err(GameError::InvalidOption(format!(
            "variant '{name}' must specify at least one material override"
        )));
    }

    Ok(MaterialVariant {
        name: name.to_string(),
        overrides,
    })
}
