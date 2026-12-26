//! Recipes to picture files and the texture set (`set.json`) that names them.

use crate::eval::Compiled;
use crate::{compile_with, output, parse, render, Value, EXTRAS};
use sculta_core::roots::Roots;
use sculta_core::units::Unit;
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};

/// Largest picture side. A larger one needs several gigabytes while it renders.
pub const MAX_SIZE: u32 = 4096;
/// Most work of one run: expressions of the recipe times points drawn. The machine needs about a
/// minute or two for this much.
const MAX_RENDER: u64 = 100_000_000_000;
/// Most variants one sheet shows.
const MAX_SHEET: usize = 100;
/// Picture side of one variant on a sheet, which shows thumbnails.
const SHEET_SIZE: u32 = 256;
/// Metres one repeat of a picture covers when `tile` is not given.
const DEFAULT_TILE_M: f64 = 0.5;
/// Letter height in pixels a recipe's text is raised to, and below which a warning is given.
const TEXT_PX_TARGET: f32 = 16.0;
const TEXT_PX_MIN: f32 = 12.0;
/// Side up to which a picture grows to keep its text legible.
const TEXT_MAX_SIZE: u32 = 2048;

/// A recipe and the name of the material it makes.
pub struct Material {
    pub name: String,
    pub source: String,
}

impl Material {
    /// Read a recipe file. The material is named after the file.
    pub fn read(path: &Path, roots: &Roots) -> Result<Self, String> {
        roots.check(path, "recipe")?;
        let at = |e: std::io::Error| format!("cannot read '{}': {e}", path.display());
        let source = std::fs::read_to_string(path).map_err(at)?;
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Self { name, source })
    }

    fn compile(&self, seed: u32, params: &[(String, Value)]) -> Result<Compiled, String> {
        let fail = |e: parse::Error| format!("{}: {e}", self.name);
        let c = compile_with(&parse::parse(&self.source).map_err(fail)?, seed, params).map_err(fail)?;
        if c.uses_mesh {
            return Err(format!(
                "{}: this recipe reads the shape of a model (wpos, n, edge, ...), which this tool does not have",
                self.name
            ));
        }
        Ok(c)
    }

    /// Refuse `count` pictures of `size` when one is too large or they take too long.
    fn fits(&self, c: &Compiled, size: u32, count: usize) -> Result<(), String> {
        if size > MAX_SIZE {
            return Err(format!("{}: a picture may be at most {MAX_SIZE} pixels a side, got {size}", self.name));
        }
        let points = (u64::from(size) * u64::from(c.aa)).pow(2) * count as u64;
        if points.saturating_mul(u64::from(c.work)) > MAX_RENDER {
            return Err(format!(
                "{}: this would take too long to draw; use a smaller size, a lower `aa`, or shorter loops",
                self.name
            ));
        }
        Ok(())
    }

    /// Whether `bake` takes the recipe, and what it is made of.
    pub fn check(&self, params: &[(String, Value)]) -> Result<String, String> {
        let c = self.compile(1, params)?;
        self.fits(&c, picture_size(&c, None), 1)?;
        let info = crate::check_with(&self.source, 1, params).map_err(|e| format!("{}: {e}", self.name))?;
        Ok(format!("{}: {info}", self.name))
    }
}

pub struct BakeOptions {
    pub seed: u32,
    /// Picture side; `None` takes the recipe's own `size`.
    pub size: Option<u32>,
    pub params: Vec<(String, Value)>,
    /// Size of one repeat, in `unit`. `None` keeps the one in the set, or takes half a metre.
    pub tile: Option<f64>,
    /// `None` counts in metres.
    pub unit: Option<Unit>,
}

impl Default for BakeOptions {
    fn default() -> Self {
        Self { seed: 1, size: None, params: Vec::new(), tile: None, unit: None }
    }
}

/// Write each material's pictures to `out` and add them to `out/set.json`. What the set says of
/// other materials, and of these beside their pictures, stays. Returns one line per material and
/// warning. Nothing is written when a recipe fails.
pub fn bake(materials: &[Material], out: &Path, opts: &BakeOptions, roots: &Roots) -> Result<Vec<String>, String> {
    let set_path = out.join("set.json");
    let mut set = read_set(&set_path, roots)?;
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut lines = Vec::new();
    for (i, material) in materials.iter().enumerate() {
        let name = &material.name;
        if materials[..i].iter().any(|m| m.name.eq_ignore_ascii_case(name)) {
            return Err(format!("two recipes make a material '{name}'; rename one file"));
        }
        let mut known = set["materials"].as_object().into_iter().flat_map(|m| m.keys());
        if let Some(other) = known.find(|k| *k != name && k.eq_ignore_ascii_case(name)) {
            return Err(format!("the set already has a material '{other}'; rename the recipe '{name}'"));
        }
        let mut c = material.compile(opts.seed, &opts.params)?;
        let entry = &mut set["materials"][name.as_str()];
        let meters = opts.unit.unwrap_or_default().meters_per_unit();
        let stored = entry["tile"].as_f64().filter(|_| opts.tile.is_none());
        let tile = opts.tile.or(stored).unwrap_or(DEFAULT_TILE_M / meters);
        if !(tile.is_finite() && tile > 0.0) {
            return Err(format!("{name}: tile must be a number above 0, got {tile}"));
        }
        if c.depth > 0.0 {
            // A `bump` of 1 is relief 3% as deep as one repeat is wide.
            c.bump = c.depth / (0.03 * (tile * meters) as f32);
        }
        let size = picture_size(&c, opts.size);
        material.fits(&c, size, 1)?;
        // The extra layers have no place in a set, so they are named below and not drawn.
        let extras = std::mem::take(&mut c.extras);
        let img = render(&c, size, c.aa);
        c.extras = extras;
        lines.push(format!("{name}: {size} px, one repeat is {tile} wide"));
        lines.extend(warnings(&c, &img, size, &opts.params).into_iter().map(|w| format!("WARN {name}: {w}")));
        if c.depth > 0.0 && opts.unit.is_none() && stored.is_some_and(|t| t != DEFAULT_TILE_M) {
            lines.push(format!(
                "WARN {name}: the bumps are made for a repeat of {tile} metres; if the set counts in another unit, give --unit"
            ));
        }
        if let Some(entry) = entry.as_object_mut() {
            entry.remove("emissive");
            if img.alpha.is_none() {
                entry.remove("alpha");
            }
        }
        for (map, png) in output::maps(&img)? {
            let file = format!("{name}_{map}.png");
            entry[map] = json!(file);
            files.push((out.join(file), png));
        }
        if img.alpha.is_some() && !entry["alpha"].is_object() {
            entry["alpha"] = json!({"mode": "mask", "cutoff": 0.5});
        }
        entry["tile"] = json!(tile);
    }
    let mut text = serde_json::to_string_pretty(&set).map_err(|e| e.to_string())?;
    text.push('\n');
    files.push((set_path.clone(), text.into_bytes()));
    write_all(&files, roots)?;
    lines.push(format!("set: {}", set_path.display()));
    Ok(lines)
}

/// Write one picture to `out` showing the recipe once per seed, lit from the top left.
pub fn sheet(
    material: &Material,
    seeds: &[u32],
    params: &[(String, Value)],
    out: &Path,
    roots: &Roots,
) -> Result<(), String> {
    if seeds.is_empty() || seeds.len() > MAX_SHEET {
        return Err(format!("a sheet shows 1 to {MAX_SHEET} seeds, got {}", seeds.len()));
    }
    let mut shown = Vec::with_capacity(seeds.len());
    for &seed in seeds {
        let mut c = material.compile(seed, params)?;
        material.fits(&c, SHEET_SIZE, seeds.len())?;
        c.extras.clear();
        let img = render(&c, SHEET_SIZE, c.aa);
        let normals = output::normals(&img);
        shown.push((seed, img, normals));
    }
    let items: Vec<_> = shown.iter().map(|(seed, img, normals)| (*seed, img, normals.as_slice())).collect();
    write_all(&[(out.to_path_buf(), output::contact_sheet(&items)?)], roots)
}

fn read_set(path: &Path, roots: &Roots) -> Result<Json, String> {
    roots.check(path, "texture set")?;
    let at = |e: &dyn std::fmt::Display| format!("cannot use '{}': {e}", path.display());
    let mut set: Json = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| at(&e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(at(&e)),
    };
    let Some(top) = set.as_object_mut() else {
        return Err(at(&"it is not a texture set"));
    };
    let materials = top.entry("materials").or_insert_with(|| json!({}));
    match materials.as_object() {
        Some(m) if m.values().all(Json::is_object) => Ok(set),
        _ => Err(at(&"its materials are not a texture set's")),
    }
}

/// Every path is checked before the first is written.
fn write_all(files: &[(PathBuf, Vec<u8>)], roots: &Roots) -> Result<(), String> {
    for (path, _) in files {
        roots.check(path, "output")?;
    }
    for (path, bytes) in files {
        let at = |e: std::io::Error| format!("cannot write '{}': {e}", path.display());
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(at)?;
        }
        std::fs::write(path, bytes).map_err(at)?;
    }
    Ok(())
}

/// The side asked for, or the recipe's own, doubled until its smallest text is legible.
fn picture_size(c: &Compiled, asked: Option<u32>) -> u32 {
    if let Some(size) = asked {
        return size;
    }
    let mut size = c.size;
    if c.has_text {
        render(c, 96, 1);
        if let Some(fraction) = c.text_px(1).filter(|f| *f > 0.0) {
            // Half a pixel of slack: text of 15.9 px does not double the picture.
            while size as f32 * fraction < TEXT_PX_TARGET - 0.5 && size * 2 <= TEXT_MAX_SIZE {
                size *= 2;
            }
        }
    }
    size
}

/// What the recipe says that the pictures or the texture set cannot show.
fn warnings(c: &Compiled, img: &output::Images, size: u32, params: &[(String, Value)]) -> Vec<String> {
    let mut out = c.warnings.clone();
    if !c.wrap[0] || !c.wrap[1] {
        out.push("it does not say `tile`, so a line shows where the picture repeats".into());
    }
    if c.uses_aspect && !c.tile && !params.iter().any(|(name, _)| name == "aspect") {
        out.push("it reads `aspect`, taken as 1 (square); set the face's width/height with --set aspect=N".into());
    }
    if let Some(px) = c.text_px(size).filter(|px| *px < TEXT_PX_MIN) {
        out.push(format!("its smallest text is only {px:.0} pixels tall; use a larger --size"));
    }
    let extras: Vec<&str> = c.extras.iter().map(|e| EXTRAS[e.0].name).chain(c.comb.map(|_| "comb")).collect();
    if !extras.is_empty() {
        out.push(format!("a texture set cannot hold {}, so it is left out", extras.join(", ")));
    }
    let look = &c.look;
    for (set, header) in [
        (look.nearest, "filter nearest"),
        (look.lossless, "lossless"),
        (look.unlit, "unlit"),
        (look.shells.is_some(), "shells"),
        (look.coat_bumpy, "coat bumpy"),
    ] {
        if set {
            out.push(format!("`{header}` has no effect here"));
        }
    }
    if img.emit.iter().flatten().flatten().any(|v| *v > 1.0) {
        out.push("`emit` above 1 is written as 1".into());
    }
    out
}
