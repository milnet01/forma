//! The texture set: the JSON contract callers write (spec §4.3).

use crate::glb::{cross, dot, normalize};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Most decals one call may place (spec §4.7).
pub const MAX_DECALS: usize = 256;
/// A decal's `up` closer to its `normal` than this (sine of the angle) is refused.
const PARALLEL_TOLERANCE: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Projection {
    #[default]
    Box,
    Cylinder,
    Keep,
}

/// The four picture slots a material can fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapSlot {
    Base,
    Normal,
    Orm,
    Emissive,
}

impl MapSlot {
    /// The texture-set spelling.
    pub fn name(self) -> &'static str {
        match self {
            MapSlot::Base => "base",
            MapSlot::Normal => "normal",
            MapSlot::Orm => "orm",
            MapSlot::Emissive => "emissive",
        }
    }
}

impl MaterialTex {
    /// Every slot with its path, if given, in a fixed order.
    pub fn maps(&self) -> [(MapSlot, Option<&PathBuf>); 4] {
        [
            (MapSlot::Base, self.base.as_ref()),
            (MapSlot::Normal, self.normal.as_ref()),
            (MapSlot::Orm, self.orm.as_ref()),
            (MapSlot::Emissive, self.emissive.as_ref()),
        ]
    }
}

impl Projection {
    /// The texture-set spelling.
    pub fn name(self) -> &'static str {
        match self {
            Projection::Box => "box",
            Projection::Cylinder => "cylinder",
            Projection::Keep => "keep",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    #[default]
    Z,
}

/// The maps and projection for one material name.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialTex {
    pub base: Option<PathBuf>,
    pub normal: Option<PathBuf>,
    pub orm: Option<PathBuf>,
    pub emissive: Option<PathBuf>,
    pub project: Projection,
    /// Size of one picture repeat, in the scene's model unit.
    pub tile: f64,
    pub axis: Axis,
    /// `Some(cutoff)` when `alpha.mode` is `mask`.
    pub mask_cutoff: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decal {
    pub name: String,
    pub image: PathBuf,
    pub at: [f64; 3],
    pub normal: [f64; 3],
    pub up: [f64; 3],
    pub size: [f64; 2],
    /// Model units; `None` means 0.2 mm converted to the scene unit.
    pub lift: Option<f64>,
    pub cutoff: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextureSet {
    pub materials: BTreeMap<String, MaterialTex>,
    pub decals: Vec<Decal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSet {
    #[serde(default)]
    materials: BTreeMap<String, RawMaterial>,
    #[serde(default)]
    decals: Vec<RawDecal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMaterial {
    base: Option<String>,
    normal: Option<String>,
    orm: Option<String>,
    emissive: Option<String>,
    #[serde(default)]
    project: Projection,
    tile: Option<f64>,
    #[serde(default)]
    axis: Axis,
    alpha: Option<RawAlpha>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAlpha {
    mode: String,
    cutoff: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDecal {
    name: String,
    image: String,
    at: [f64; 3],
    normal: [f64; 3],
    #[serde(default = "default_up")]
    up: [f64; 3],
    size: [f64; 2],
    lift: Option<f64>,
    cutoff: Option<f64>,
}

fn default_up() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

impl TextureSet {
    /// Parse and check a texture set. Relative image paths resolve against `base_dir`.
    pub fn from_value(value: &Value, base_dir: &Path) -> Result<Self, String> {
        let raw: RawSet =
            serde_json::from_value(value.clone()).map_err(|e| format!("texture set: {e}"))?;
        let resolve = |s: &str| -> PathBuf {
            let p = Path::new(s);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                base_dir.join(p)
            }
        };
        let mut materials = BTreeMap::new();
        for (name, m) in raw.materials {
            let tile = m.tile.unwrap_or(1.0);
            if !(tile.is_finite() && tile > 0.0) {
                return Err(format!(
                    "material '{name}': tile must be a number above 0, got {tile}"
                ));
            }
            let mask_cutoff = match m.alpha {
                None => None,
                Some(a) if a.mode == "mask" => {
                    Some(check_cutoff(a.cutoff, &format!("material '{name}'"))?)
                }
                Some(a) => {
                    return Err(format!(
                        "material '{name}': alpha.mode '{}' is not supported (use \"mask\")",
                        a.mode
                    ))
                }
            };
            let tex = MaterialTex {
                base: m.base.as_deref().map(resolve),
                normal: m.normal.as_deref().map(resolve),
                orm: m.orm.as_deref().map(resolve),
                emissive: m.emissive.as_deref().map(resolve),
                project: m.project,
                tile,
                axis: m.axis,
                mask_cutoff,
            };
            materials.insert(name, tex);
        }
        if raw.decals.len() > MAX_DECALS {
            return Err(format!(
                "{} decals given; the limit is {MAX_DECALS}",
                raw.decals.len()
            ));
        }
        let mut seen = BTreeSet::new();
        let mut decals = Vec::with_capacity(raw.decals.len());
        for d in raw.decals {
            decals.push(check_decal(d, &mut seen, &resolve)?);
        }
        Ok(Self { materials, decals })
    }

    /// Every image path, in the order the files are read and checked: materials by name,
    /// then decals. The output's image order is set elsewhere, by first use in `glb::apply`.
    pub fn image_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for m in self.materials.values() {
            out.extend(m.maps().into_iter().filter_map(|(_, p)| p.cloned()));
        }
        out.extend(self.decals.iter().map(|d| d.image.clone()));
        out
    }
}

fn check_cutoff(raw: Option<f64>, who: &str) -> Result<f64, String> {
    let c = raw.unwrap_or(0.5);
    if !(0.0..=1.0).contains(&c) {
        return Err(format!("{who}: cutoff must be between 0 and 1, got {c}"));
    }
    Ok(c)
}

fn check_decal(
    d: RawDecal,
    seen: &mut BTreeSet<String>,
    resolve: &dyn Fn(&str) -> PathBuf,
) -> Result<Decal, String> {
    let who = format!("decal '{}'", d.name);
    if d.name.is_empty() {
        return Err("a decal has an empty name".into());
    }
    if !seen.insert(d.name.clone()) {
        return Err(format!("{who}: the name is used twice"));
    }
    let finite = |v: &[f64]| v.iter().all(|x| x.is_finite());
    if !finite(&d.at) || !finite(&d.normal) || !finite(&d.up) {
        return Err(format!("{who}: at, normal and up must be finite numbers"));
    }
    if !(d.size[0].is_finite() && d.size[1].is_finite() && d.size[0] > 0.0 && d.size[1] > 0.0) {
        return Err(format!("{who}: size must be two numbers above 0"));
    }
    if d.lift.is_some_and(|l| !l.is_finite()) {
        return Err(format!("{who}: lift must be a finite number"));
    }
    let n = normalize(d.normal).ok_or_else(|| format!("{who}: normal must not be zero"))?;
    let u = normalize(d.up).ok_or_else(|| format!("{who}: up must not be zero"))?;
    let sin_angle = cross(n, u);
    if dot(sin_angle, sin_angle).sqrt() < PARALLEL_TOLERANCE {
        return Err(format!("{who}: up must not be parallel to normal"));
    }
    Ok(Decal {
        cutoff: check_cutoff(d.cutoff, &who)?,
        name: d.name,
        image: resolve(&d.image),
        at: d.at,
        normal: d.normal,
        up: d.up,
        size: d.size,
        lift: d.lift,
    })
}
