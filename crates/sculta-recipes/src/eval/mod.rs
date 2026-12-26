//! Compiles the AST to a typed tree (static types, folded constants, tiling periods), then
//! evaluates it per sample.
use crate::brick::{self, At, Prep, BRICKS};
use crate::font;
use crate::noise;
use crate::parse::{err, named_color, Def, Error, Expr, Op, Program, Value};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

mod args;
mod defs;
mod expr;
mod lazy;
mod pattern;
mod run;
mod sdf;
#[cfg(test)]
mod tests;
mod text;
pub use run::*;
use {
    args::{int_text, sel_idx},
    lazy::{lazy_slots, text_flow},
    sdf::{
        cover, sd_bez, sd_ellipse, sd_poly, sd_rect, sd_seg, sd_star, smin, smooth01, text_mask,
        AUTO_SOFT,
    },
};

/// Value lanes; sized by the widest record of the registry (see [`brick::LANES`]).
pub type V = [f32; brick::LANES];
pub const Z: V = [0.0; brick::LANES];

/// A vec3 constant.
fn v3(c: [f32; 3]) -> V {
    let mut v = Z;
    v[..3].copy_from_slice(&c);
    v
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ty {
    F,
    V2,
    V3,
    /// Record of a pattern builtin: index into [`BRICKS`], and for an entry with constant
    /// fields ([`brick::Brick::fold`]) its parameters in `Cx::recs` (else 0).
    Rec(u8, u16),
}
impl Ty {
    pub fn w(self) -> u8 {
        match self {
            Ty::F => 1,
            Ty::V2 => 2,
            Ty::V3 => 3,
            Ty::Rec(b, _) => BRICKS[b as usize].width(),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Ty::F => "float",
            Ty::V2 => "vec2",
            Ty::V3 => "vec3",
            Ty::Rec(b, _) => BRICKS[b as usize].name,
        }
    }
    fn rec(self) -> Option<&'static brick::Brick> {
        match self {
            Ty::Rec(b, _) => Some(&BRICKS[b as usize]),
            _ => None,
        }
    }
    fn num(self) -> bool {
        matches!(self, Ty::F | Ty::V2 | Ty::V3)
    }
    fn from_w(w: u8) -> Ty {
        match w {
            1 => Ty::F,
            2 => Ty::V2,
            _ => Ty::V3,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum F1 {
    Fract,
    Floor,
    Round,
    Abs,
    Sin,
    Cos,
    Sqrt,
    Exp,
    Neg,
    Sign,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum F2 {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Lt,
    Gt,
    Le,
    Ge,
    Min,
    Max,
    Step,
    Poster,
    Mod,
    Atan2,
}
#[derive(Clone, Copy, Debug)]
pub enum F3 {
    Mix,
    Clamp,
    Smooth,
}
#[derive(Clone, Copy, Debug)]
pub enum NK {
    Value,
    Perlin,
    Fbm,
    Ridged,
}

/// Noise coordinate: q = p * sc, integer period `per` (0 = none).
#[derive(Debug)]
pub struct Coord {
    pub p: N,
    pub pw: u8,
    pub sc: [f32; 2],
    pub per: [i32; 2],
    /// d(component)/d(uv) before fitting (rows x, y): maps the coordinate back to uv.
    pub d: [[f32; 2]; 2],
}

impl Coord {
    /// uv of the fitted coordinate (x, y), up to a constant offset; None if it does not span uv.
    pub fn uv(&self, x: f32, y: f32) -> Option<[f32; 2]> {
        let a = [0, 1].map(|i| self.d[i].map(|v| v * self.sc[i]));
        let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
        if self.pw != 2 || det.abs() < 1e-9 {
            return None;
        }
        Some([
            (a[1][1] * x - a[0][1] * y) / det,
            (a[0][0] * y - a[1][0] * x) / det,
        ])
    }
}

#[derive(Debug)]
pub enum N {
    Const(V),
    Slot(u16),
    Uv,
    Pos(f32),
    /// Mesh input (see [`MESH`]): offset in the sample's mesh values, width.
    Mesh(u8, u8),
    Un(F1, Box<N>, u8),
    Bi(F2, Box<N>, Box<N>, u8, u8, u8),
    Tri(F3, Box<[N; 3]>, [u8; 3], u8),
    Gather(Vec<(N, u8)>),
    Swz(Box<N>, [u8; 3], u8),
    Length(Box<N>, u8),
    Dot(Box<N>, Box<N>, u8),
    Lum(Box<N>),
    Hash(Box<N>, u8, u32),
    Noise(Box<Coord>, NK, u32, f32, f32, u32),
    /// Pattern builtin: coordinate, [`BRICKS`] index, parameter values, seed.
    Brick(Box<Coord>, u8, Box<[f32]>, u32),
    Warp(Box<Coord>, f32, u32, f32, u32),
    Stripes(Box<N>, f32, f32),
    Gauss(u32),
    /// Ordered-dither threshold 0..1 (8×8 Bayer matrix), in blocks of this many pixels.
    Bayer(u32),
    Blur(u16, u8),
    /// sel(i, a0..an): index, choices (node, width), result width.
    Sel(Box<N>, Vec<(N, u8)>, u8),
    Text(Box<TextN>),
    /// Shape distance, coordinate transform or edge mask (see [`SdN`]).
    Sd(Box<SdN>),
}

/// Vector-drawing function: signed distance (`circle` … `poly`), coordinate transform
/// (`rot`, `radial`), combination (`smin`) or mask of a distance (`fill` … `glow`).
#[derive(Debug)]
pub enum Sd {
    Circle,
    Rect,
    Ellipse,
    Seg,
    Bez,
    /// Points, inner radius / outer radius.
    Star(f32, f32),
    /// Constant vertices (3..=64).
    Poly(Box<[[f32; 2]]>),
    /// Smoothing width k.
    Smin(f32),
    Rot,
    /// Number of sectors.
    Radial(f32),
    Fill,
    Stroke,
    Bevel,
    Glow,
}

#[derive(Debug)]
pub struct SdN {
    pub f: Sd,
    /// Arguments in the order of the signature (at most 4), and their widths.
    pub a: Box<[N]>,
    pub w: [u8; 4],
    /// `fill`/`stroke`: explicit edge softness (half-width of the ramp, units of d), else
    /// `AUTO_SOFT * px / res` with `px` = units of d per uv unit (about one pixel).
    pub soft: Option<f32>,
    pub px: f32,
}

/// Text: fixed string (glyphs already placed, width), integer evaluated per pixel, or
/// string chosen per pixel (index like sel(), strings already placed).
#[derive(Debug)]
pub enum TextSrc {
    Fixed(Vec<font::Placed>, f32),
    Num(N),
    Pick(N, Vec<(Vec<font::Placed>, f32)>),
}

#[derive(Debug)]
pub struct TextN {
    pub src: TextSrc,
    /// Evaluation coordinate and text position (vec2, per pixel).
    pub p: N,
    pub at: N,
    /// Font units per coordinate unit (CAP / size); 0 = only `fit` sets the size.
    pub k: f32,
    pub cs: [f32; 2],
    /// Per-pixel rotation (degrees); otherwise `cs`.
    pub rot: Option<N>,
    /// Box (width, height in units of p) the text must fit in, and node width.
    pub fit: Option<(N, u8)>,
    /// Width of the `fit_ref` string (font units): `fit` scales the wider of it and the text.
    pub fit_w: f32,
    pub aspect: f32,
    /// Stroke half-width and glyph spacing, in font units.
    pub hw: f32,
    pub gap: f32,
    pub align: f32,
    pub slant: f32,
    /// Size of one pixel in units of p, times the resolution.
    pub px: f32,
    /// `textd`: signed distance to the ink (units of p) instead of the coverage mask.
    pub dist: bool,
}

pub type Lin = [[f32; 2]; 3];
const LZ: Lin = [[0.0; 2]; 3];

#[derive(Debug)]
pub struct BlurPass {
    pub stmt: usize,
    pub node: N,
    pub w: u8,
    pub radius: f32,
    /// `grad`: the buffer keeps the image-space gradient of the float `node` (2 channels).
    pub grad: bool,
    /// `dist`: the buffer keeps the signed distance (uv units) to the border of `node` > 0.5.
    pub dist: bool,
    /// `shadow`: the buffer keeps the cast shadow of the height `node`: (direction the shadows
    /// fall, unit vector in uv; length cast by a step of 1; softness), see [`crate::noise::shadow`].
    pub shadow: Option<[f32; 4]>,
}

pub struct Compiled {
    /// Likely mistakes that still compile (`heigth = ...`, an output this format lacks).
    pub warnings: Vec<String>,
    pub stmts: Vec<(u16, N)>,
    pub nslots: usize,
    pub blurs: Vec<BlurPass>,
    pub base: (u16, Ty),
    pub rough: Option<u16>,
    pub metal: Option<u16>,
    pub height: Option<u16>,
    pub alpha: Option<u16>,
    /// `emit` output: emitted colour (rgb, or grey float), baked to an emissive texture.
    pub emit: Option<(u16, Ty)>,
    /// Outputs of [`EXTRAS`] the source sets: (index in `EXTRAS`, slot, type).
    pub extras: Vec<(usize, u16, Ty)>,
    /// `comb` output (vec2, uv axes): where fur shells lean, read per vertex (see
    /// [`crate::sample`]); not an image.
    pub comb: Option<u16>,
    pub size: u32,
    pub tile: bool,
    /// Axes that repeat (u, v), see [`crate::parse::Program::wrap`].
    pub wrap: [bool; 2],
    pub aa: u32,
    pub bump: f32,
    /// `depth` header in metres (0: unset): the bake sets `bump` from it and the tile length.
    pub depth: f32,
    pub look: crate::parse::Look,
    /// How many expressions the source came to: with the pixels, the time a render takes.
    pub work: u32,
    /// The source reads the built-in input `face` / `aspect` (not shadowed by a variable).
    pub uses_face: bool,
    /// The source reads a mesh input ([`MESH`]): the bake lays it out over the mesh surface.
    pub uses_mesh: bool,
    pub uses_aspect: bool,
    /// The source takes the `color` of the script's `mat()`: it reads the built-in input
    /// `color` or declares `param color`.
    pub uses_color: bool,
    /// The source calls `text()`.
    pub has_text: bool,
    /// Smallest cap height drawn so far by a `text()` whose ink reaches an output map, as a
    /// fraction of the image side (f32 bits, +inf until such ink is drawn): filled by
    /// rendering, independent of the resolution. Text masked out (multiplied by 0, the unused
    /// side of a `mix`, a variable no output reads) does not count, see [`Ctx::ink`].
    pub text_min: Arc<AtomicU32>,
    /// Per statement (and per blur pass): it may show text, so it is evaluated with text
    /// tracking (see [`Ctx::ink`]); the others skip it.
    pub stmt_text: Vec<bool>,
    pub blur_text: Vec<bool>,
    /// Per slot: computed on demand when read (see [`lazy_slots`]) rather than in statement
    /// order, and the statement that computes it.
    pub lazy: Vec<bool>,
    pub slot_stmt: Vec<u32>,
    /// Per blur pass: which statements before it the pass needs (see [`lazy::pass_needs`]).
    pub pass_need: Vec<Vec<bool>>,
}

impl Compiled {
    /// Everything a render depends on, as text: two programs with the same key draw the same
    /// images (inputs and parameters are folded into the tree), so one render serves both.
    pub fn render_key(&self) -> String {
        format!(
            "{:?}|{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{:?}|{}|{}|{:?}|{:?}|{:?}|{:?}",
            self.stmts,
            self.blurs,
            self.nslots,
            self.base,
            self.rough,
            self.metal,
            self.height,
            self.alpha,
            self.emit,
            self.extras,
            self.size,
            self.tile,
            self.wrap,
            self.aa,
            self.bump,
            self.stmt_text,
            self.blur_text,
            self.lazy,
            self.slot_stmt,
        )
    }

    /// Cap height in pixels of the smallest text drawn by the renders done so far, for an image
    /// `res` pixels wide; `None` when no text left ink.
    pub fn text_px(&self, res: u32) -> Option<f32> {
        let f = f32::from_bits(self.text_min.load(Ordering::Relaxed));
        f.is_finite().then_some(f * res as f32)
    }

    /// Records text of cap height `frac` (fraction of the image side) shown by an output map.
    pub fn record_text(&self, frac: f32) {
        // positive f32 bits order like the floats
        if frac.is_finite() && frac.to_bits() < self.text_min.load(Ordering::Relaxed) {
            self.text_min.fetch_min(frac.to_bits(), Ordering::Relaxed);
        }
    }
}

/// Built-in constant inputs, set like params (`--set face=0`, or by the bake per atlas cell):
/// `face` (0 side, 1 top, 2 bottom), `aspect` (width/height of the textured face) and `color`
/// (colour, default white: the `color=` of the script's `mat()`, per instance with a list).
pub const INPUTS: [&str; 3] = ["face", "aspect", "color"];

/// Mesh inputs, read per texel when the bake lays the texture out over the mesh surface:
/// (name, offset in the sample's mesh values, width). `wpos` world position (script frame,
/// metres), `n` surface normal, `fid` / `iid` random 0..1 per facet / per instance, `edge`
/// distance (m) to the nearest sharp edge of the facet, `curv` that edge's bend (1 = 90°
/// convex, -1 concave), `fpos` the facet's centre (one value per facet: flat low-poly colours),
/// `bend` the surface's curvature (1/m, convex > 0: worn rounded edges), `ao` the share of
/// the sky each point sees among the parts of its material (1 open, 0 enclosed: dirt in hollows),
/// `opos`/`onrm` position and normal in the part's own frame (its centre, its main axes: the
/// pattern follows a part moved or turned, and copies of it).
pub const MESH: [(&str, u8, u8); 11] = [
    ("wpos", 0, 3),
    ("n", 3, 3),
    ("fid", 6, 1),
    ("iid", 7, 1),
    ("edge", 8, 1),
    ("curv", 9, 1),
    ("fpos", 10, 3),
    ("bend", 13, 1),
    ("ao", 14, 1),
    ("opos", 15, 3),
    ("onrm", 18, 3),
];
/// Mesh values per sample (see [`MESH`]).
pub const MESH_W: usize = 21;

#[derive(Clone)]
struct Var {
    slot: u16,
    ty: Ty,
    lin: Lin,
    k: Option<V>,
}

/// String value: fixed, or chosen per pixel (index slot, choices).
#[derive(Clone)]
enum StrV {
    One(String),
    Pick(u16, Vec<String>),
}

/// Binding of a local name (def argument or local, reduction index).
#[derive(Clone)]
enum Bound {
    V(Var),
    S(StrV),
    /// Record returned by a block `def` (fields resolved at compile time).
    R(Rec),
}

/// Fields of a record value, in order.
type Rec = std::rc::Rc<Vec<(String, Bound)>>;

/// What a binding replaced, restored by [`Cx::unbind`].
type Saved = (Option<Var>, Option<StrV>, Option<Rec>);

/// Total reduction iterations unrolled per program.
const MAX_UNROLL: u32 = 4096;
/// Maximum nesting of compiled expressions, def expansion included (same bound as the parser).
const MAX_DEPTH: usize = crate::parse::MAX_DEPTH;
/// Def calls nested inside each other (each level costs large compiler stack frames).
const MAX_DEF_NESTING: usize = 32;
/// Expressions compiled per program, def expansion and unrolling included.
const MAX_WORK: u32 = 200_000;
/// Most looks at whether an expression is a string.
const MAX_STR_VISITS: u32 = 5_000_000;
/// Slots per program (statements, def arguments, hidden values).
const MAX_SLOTS: u16 = 60_000;
/// Whole-image passes per program (`blur`, `grad`): each one holds an image in memory.
const MAX_PASSES: usize = 16;

struct Cx {
    seed: u32,
    site: u32,
    has_text: bool,
    scale: f32,
    tile: bool,
    wrap: [bool; 2],
    line: usize,
    /// Compile-time notices (a tiled coordinate whose frequency had to change, ...).
    warn: Vec<String>,
    vars: HashMap<String, Var>,
    /// String variables (`param label = "17"`, `s = "EVEN"`), usable in text().
    strs: HashMap<String, StrV>,
    /// Record variables (`w = flatsawn(p)`), read field by field (`w.ring`).
    records: HashMap<String, Rec>,
    /// Slots of the variables read by name (for the unread-output warnings).
    read: std::collections::HashSet<u16>,
    nslots: u16,
    blurs: Vec<BlurPass>,
    /// Compiled statements (including the hidden slots of def arguments).
    out: Vec<(u16, N)>,
    defs: HashMap<String, Def>,
    /// Defs being expanded (recursion detection).
    stack: Vec<String>,
    /// Per def being expanded: its parameters and locals with what each one hides. A def
    /// sees the names of the program, never those of the def calling it.
    frames: Vec<Vec<(String, Saved)>>,
    unrolled: u32,
    /// Current nesting of [`Cx::expr`] (def bodies expanded in place included).
    depth: usize,
    /// Expressions compiled so far (budget against exponential def expansion).
    work: u32,
    /// Calls of [`Cx::is_str_d`] so far.
    str_visits: std::cell::Cell<u32>,
    /// Parameters of the records with constant fields (see [`Ty::Rec`]).
    recs: Vec<Vec<f32>>,
    /// Values of [`INPUTS`] (`face`, `aspect`, then the `color` rgb) and whether each one is read.
    env: [f32; 2],
    color: [f32; 3],
    used: [bool; 3],
    /// A mesh input is read.
    mesh: bool,
}

type R = Result<(N, Ty, Lin), Error>;

pub const FUNCS: &[&str] = &[
    "rgb",
    "vec",
    "mix",
    "clamp",
    "smoothstep",
    "step",
    "fract",
    "floor",
    "round",
    "abs",
    "sin",
    "cos",
    "sqrt",
    "exp",
    "min",
    "max",
    "pow",
    "posterize",
    "length",
    "dot",
    "lum",
    "hash",
    "noise",
    "perlin",
    "fbm",
    "ridged",
    "warp",
    "stripes",
    "gauss",
    "blur",
    "rand",
    "pick",
    "mod",
    "sel",
    "text",
    "sum",
    "prod",
    "atan2",
];

/// Vector-drawing functions. Not reserved: a `def` of the same name (written before they
/// existed) replaces the built-in, and variables may use the names.
pub const SHAPES: &[&str] = &[
    "circle", "rect", "ellipse", "seg", "bez", "poly", "star", "smin", "rot", "radial", "fill",
    "stroke", "bevel", "glow", "textd", "sign", "grad",
];

/// Functions added after scripts could name things so: not reserved, a `def` of the same
/// name replaces the built-in and variables may use the names (like [`SHAPES`]).
pub const LATE: &[&str] = &["ramp", "dist", "outline", "dither", "shadow"];

/// Every built-in function name: [`FUNCS`], [`SHAPES`], [`LATE`] and the patterns of the registry
/// ([`BRICKS`]). Single source for suggestions, hints and documentation checks.
pub fn builtins() -> impl Iterator<Item = &'static str> {
    FUNCS
        .iter()
        .chain(SHAPES)
        .chain(LATE)
        .copied()
        .chain(BRICKS.iter().map(|b| b.name))
}

/// Name a `def` or a variable cannot take.
fn reserved(name: &str) -> bool {
    matches!(name, "uv" | "pos")
        || FUNCS.contains(&name)
        || BRICKS.iter().any(|b| b.reserved && b.name == name)
}

/// Most vertices of a `poly`.
const MAX_POLY: usize = 64;

/// Indicative scale of a float (units of the value per uv unit, 0 = unknown): row 2 when set
/// (distances, see [`Cx::shape`]), else the norm of its known derivative.
fn sc1(l: &Lin) -> f32 {
    if l[2][0] != 0.0 {
        l[2][0].abs()
    } else {
        l[0][0].hypot(l[0][1])
    }
}

/// Indicative scale of each component of a vec2 (units per uv unit, 0 = unknown): norm of its
/// known derivative, else row 2 (`.local`, `rot`, `radial`, `abs`…).
fn sc2(l: &Lin) -> [f32; 2] {
    let f = |i: usize| {
        let r = l[i][0].hypot(l[i][1]);
        if r > 0.0 {
            r
        } else {
            l[2][i].abs()
        }
    };
    [f(0), f(1)]
}

/// Scale of a value of width `w` (≤ 2) per component, as stored in row 2.
fn sc_row(l: &Lin, w: u8) -> [f32; 2] {
    match w {
        1 => [sc1(l), 0.0],
        2 => sc2(l),
        _ => [0.0; 2],
    }
}

/// Lin of a value known only by its scale (row 2).
fn lin_sc(s: [f32; 2]) -> Lin {
    [[0.0; 2], [0.0; 2], s]
}

/// Keeps only the scale (row 2) of a float or vec2 result whose derivative is unknown.
fn keep_sc(l: Lin, t: Ty) -> Lin {
    if t.w() <= 2 {
        lin_sc(l[2])
    } else {
        LZ
    }
}

/// Scale of a coordinate component that follows a single uv axis (|d/du| or |d/dv|), if so.
pub fn axis_scale(row: [f32; 2]) -> Option<f32> {
    let (a, b) = (row[0].abs(), row[1].abs());
    match (a > 1e-4, b > 1e-4) {
        (true, false) => Some(a),
        (false, true) => Some(b),
        _ => None,
    }
}

/// Tile fitting of one coordinate component of gradient `row` (d/du, d/dv): (scale, period)
/// such that a whole uv period moves it by whole periods; None when unknown (not linear in uv);
/// Err(ratio) when it mixes the axes in a ratio that never closes.
fn tile_fit(row: [f32; 2], min_per: i32) -> Result<Option<(f32, i32)>, f32> {
    let (a, b) = (row[0].abs(), row[1].abs());
    if let Some(s) = axis_scale(row) {
        let n = s.round().max(min_per as f32);
        return Ok(Some((n / s, n as i32)));
    }
    if a <= 1e-4 {
        return Ok(None);
    }
    let (lo, hi) = (a.min(b), a.max(b));
    let r = hi / lo;
    let Some(m) = (1..=8).find(|&m| {
        let x = r * m as f32;
        (x - x.round()).abs() < 1e-3 * x
    }) else {
        return Err(r);
    };
    let q = (r * m as f32).round() as i32;
    let g = gcd(m, q);
    // lo -> k*m and hi -> k*q whole periods of k*g
    let k = ((lo / m as f32).round() as i32)
        .max(1)
        .max((min_per + g - 1) / g);
    Ok(Some((k as f32 * m as f32 / lo, k * g)))
}

fn gcd(a: i32, b: i32) -> i32 {
    crate::util::gcd(a.unsigned_abs(), b.unsigned_abs()) as i32
}

fn lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push(
                (prev[j] + (ca != *cb) as usize)
                    .min(prev[j + 1] + 1)
                    .min(cur[j] + 1),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}
fn suggest<'a>(w: &str, cands: impl Iterator<Item = &'a str>) -> String {
    let best = cands.map(|c| (lev(w, c), c)).min();
    match best {
        Some((d, c)) if d <= 2 => format!(" (did you mean '{c}'?)"),
        _ => String::new(),
    }
}

/// Material output beyond the core maps: a glTF extension property, written as a factor when
/// constant over the texture, else as a map.
pub struct Extra {
    pub name: &'static str,
    /// rgb (a grey float is accepted), else a float.
    pub color: bool,
    /// Value when unset (sRGB for colours), and the range it is clamped to.
    pub default: f32,
    pub range: (f32, f32),
}

/// Extension outputs, in a fixed order (bake and preview index this table):
/// `coat`/`coat_rough` (KHR_materials_clearcoat), `specular` (KHR_materials_specular, 1 = the
/// usual 4 % reflection of dielectrics), `ior` (KHR_materials_ior, constant), `sheen`/`sheen_rough`
/// (KHR_materials_sheen, cloth), `aniso`/`aniso_rot` (KHR_materials_anisotropy: strength, and the
/// direction in degrees CCW from the image x axis), `transmission` (KHR_materials_transmission),
/// `subsurface` (KHR_materials_diffuse_transmission: colour of the light through, skin, leaves),
/// `thickness` (m), `attenuation_color`, `attenuation_distance` (m) (KHR_materials_volume:
/// tinted glass, water, wax).
pub const EXTRAS: [Extra; 13] = [
    Extra {
        name: "coat",
        color: false,
        default: 0.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "coat_rough",
        color: false,
        default: 0.03,
        range: (0.0, 1.0),
    },
    Extra {
        name: "specular",
        color: false,
        default: 1.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "ior",
        color: false,
        default: 1.5,
        range: (1.0, 3.0),
    },
    Extra {
        name: "sheen",
        color: true,
        default: 0.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "sheen_rough",
        color: false,
        default: 0.5,
        range: (0.0, 1.0),
    },
    Extra {
        name: "aniso",
        color: false,
        default: 0.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "aniso_rot",
        color: false,
        default: 0.0,
        range: (-360.0, 360.0),
    },
    Extra {
        name: "transmission",
        color: false,
        default: 0.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "subsurface",
        color: true,
        default: 0.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "thickness",
        color: false,
        default: 0.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "attenuation_color",
        color: true,
        default: 1.0,
        range: (0.0, 1.0),
    },
    Extra {
        name: "attenuation_distance",
        color: false,
        default: 0.0,
        range: (0.0, 1000.0),
    },
];

/// Index of the extension output `name` in [`EXTRAS`].
pub fn extra(name: &str) -> usize {
    EXTRAS
        .iter()
        .position(|x| x.name == name)
        .expect("extension output")
}

/// The outputs a `.ftex` can set.
pub const OUTPUTS: [&str; 20] = [
    "base",
    "rough",
    "metal",
    "height",
    "alpha",
    "emit",
    "coat",
    "coat_rough",
    "specular",
    "ior",
    "sheen",
    "sheen_rough",
    "aniso",
    "aniso_rot",
    "transmission",
    "subsurface",
    "thickness",
    "attenuation_color",
    "attenuation_distance",
    "comb",
];

/// Names of other formats' maps, taken for outputs by mistake when nothing reads them.
const NOT_OUTPUTS: [&str; 16] = [
    "albedo",
    "color_out",
    "diffuse",
    "roughness",
    "metallic",
    "metalness",
    "normal",
    "bump",
    "displacement",
    "opacity",
    "emission",
    "emissive",
    "ao",
    "occlusion",
    "glossiness",
    "clearcoat",
];

/// One warning per variable that no output reads and whose name looks like an output.
fn unread_outputs(cx: &Cx) -> Vec<String> {
    let mut names: Vec<(&String, &Var)> = cx.vars.iter().collect();
    names.sort_by_key(|(_, v)| v.slot);
    names
        .into_iter()
        .filter(|(n, v)| !cx.read.contains(&v.slot) && !OUTPUTS.contains(&n.as_str()))
        .filter_map(|(n, _)| {
            // a typo of an output: 1 edit, 2 for longer names (`heigth`)
            let near = OUTPUTS
                .into_iter()
                .find(|o| lev(n, o) <= if n.len() >= 5 { 2 } else { 1 });
            if let Some(o) = near {
                Some(format!("'{n}' is never read (did you mean '{o}'?)"))
            } else if NOT_OUTPUTS.contains(&n.as_str()) {
                Some(format!(
                    "'{n}' is never read: not an output (outputs: {})",
                    OUTPUTS.join(", ")
                ))
            } else {
                None
            }
        })
        .collect()
}

fn konst(n: &N) -> Option<V> {
    if let N::Const(v) = n {
        Some(*v)
    } else {
        None
    }
}

fn row(l: &Lin, w: u8, i: usize) -> [f32; 2] {
    if w == 1 {
        l[0]
    } else {
        l[i.min(2)]
    }
}

pub fn compile(p: &Program, seed: u32) -> Result<Compiled, Error> {
    compile_with(p, seed, &[])
}

/// Compiles with overridden `param` values (`--set name=value`).
/// Runs on a large dedicated stack (the compiler recurses up to `MAX_DEPTH` levels).
pub fn compile_with(p: &Program, seed: u32, set: &[(String, Value)]) -> Result<Compiled, Error> {
    crate::parse::on_deep_stack(|| compile_here(p, seed, set))
}

fn compile_here(p: &Program, seed: u32, set: &[(String, Value)]) -> Result<Compiled, Error> {
    let mut env = [1.0f32; 2];
    let mut color = [1.0f32; 3];
    for (n, v) in set {
        if p.params.iter().any(|q| &q.name == n) {
            continue;
        }
        if n == "color" {
            color = match Value::Color(color).coerce(v) {
                Ok(Value::Color(c)) => c,
                Ok(_) => unreachable!("coerce keeps the colour type"),
                Err(e) => return err(0, format!("input 'color': {e}")),
            };
            continue;
        }
        if let Some(i) = INPUTS.iter().position(|x| x == n) {
            env[i] = match Value::Num(0.0).coerce(v) {
                Ok(Value::Num(x)) if i == 0 || x > 0.0 => x,
                _ => return err(0, format!("input '{n}' expects a number")),
            };
            continue;
        }
        let names: Vec<&str> = p.params.iter().map(|q| q.name.as_str()).collect();
        return err(
            0,
            format!(
                "param '{n}': not in the .ftex (params: {})",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ),
        );
    }
    let mut cx = Cx {
        seed: noise::hash_u32(seed.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995),
        site: 0,
        has_text: false,
        scale: p.scale,
        tile: p.tile,
        wrap: p.wrap,
        line: 0,
        warn: Vec::new(),
        vars: HashMap::new(),
        strs: HashMap::new(),
        records: HashMap::new(),
        read: Default::default(),
        nslots: 0,
        blurs: vec![],
        out: vec![],
        defs: HashMap::new(),
        stack: vec![],
        frames: vec![],
        unrolled: 0,
        depth: 0,
        work: 0,
        str_visits: std::cell::Cell::new(0),
        recs: vec![],
        env,
        color,
        used: [false; 3],
        mesh: false,
    };
    for d in &p.defs {
        if reserved(&d.name) {
            return err(
                d.line,
                format!("'{}' is reserved, pick another name", d.name),
            );
        }
        if let Some(q) = d.params.iter().find(|q| reserved(&q.0)) {
            return err(
                d.line,
                format!(
                    "def {}: parameter '{}' is reserved, pick another name",
                    d.name, q.0
                ),
            );
        }
    }
    let mut nd = 0;
    for (i, s) in p.stmts.iter().enumerate() {
        cx.line = s.line;
        while nd < p.defs.len() && p.defs[nd].at <= i {
            cx.defs.insert(p.defs[nd].name.clone(), p.defs[nd].clone());
            nd += 1;
        }
        if reserved(&s.name) {
            return err(
                s.line,
                format!("'{}' is reserved, pick another name", s.name),
            );
        }
        // param override: converted to the declared type (number, colour or string)
        let ov = match p.params.iter().find(|q| s.param && q.name == s.name) {
            Some(q) => match set.iter().rev().find(|x| x.0 == s.name) {
                Some((_, v)) => Some(match q.def.coerce(v) {
                    Ok(Value::Num(x)) => Expr::Num(x),
                    Ok(Value::Color(c)) => Expr::Col(c),
                    Ok(Value::Str(t)) => Expr::Str(t),
                    Err(e) => return err(0, format!("param {}: {e}", s.name)),
                }),
                None => None,
            },
            None => None,
        };
        let e = ov.as_ref().unwrap_or(&s.expr);
        if cx.nslots >= MAX_SLOTS {
            return cx.e("program too large (too many statements and slots)");
        }
        let slot = cx.nslots;
        cx.nslots += 1;
        if cx.is_rec(e) {
            // a record needs no slot of its own: its fields have theirs
            let r = cx.record(e)?;
            cx.vars.remove(&s.name);
            cx.strs.remove(&s.name);
            cx.records.insert(s.name.clone(), r);
            cx.out.push((slot, N::Const(Z)));
            continue;
        }
        cx.records.remove(&s.name);
        if let Some(t) = cx.str_val(e)? {
            // a string needs no real slot
            cx.vars.remove(&s.name);
            cx.strs.insert(s.name.clone(), t);
            cx.out.push((slot, N::Const(Z)));
            continue;
        }
        let (n, ty, lin) = cx.expr(e)?;
        let k = konst(&n);
        cx.out.push((slot, n));
        cx.strs.remove(&s.name);
        cx.vars.insert(s.name.clone(), Var { slot, ty, lin, k });
    }
    // the line that last sets `name`, for errors about outputs
    let at = |name: &str| {
        p.stmts
            .iter()
            .rev()
            .find(|s| s.name == name)
            .map_or(0, |s| s.line)
    };
    let taken = |name: &str| format!(" ('{name}' is an output name: rename a helper variable)");
    let get = |name: &str, want_f: bool| -> Result<Option<u16>, Error> {
        match cx.vars.get(name) {
            None => Ok(None),
            Some(v) if want_f && v.ty != Ty::F => err(
                at(name),
                format!(
                    "output '{name}' must be a float, it is a {}{}",
                    v.ty.name(),
                    taken(name)
                ),
            ),
            Some(v) => Ok(Some(v.slot)),
        }
    };
    let base = match cx.vars.get("base") {
        None => return err(0, "missing output 'base' (e.g. base = rgb(0.8,0.7,0.5))"),
        Some(v) if !matches!(v.ty, Ty::F | Ty::V3) => {
            return err(
                0,
                format!(
                    "'base' must be rgb (vec3) or float, it is a {}",
                    v.ty.name()
                ),
            );
        }
        Some(v) => (v.slot, v.ty),
    };
    let emit = match cx.vars.get("emit") {
        None => None,
        Some(v) if !matches!(v.ty, Ty::F | Ty::V3) => {
            return err(
                0,
                format!(
                    "'emit' must be rgb (vec3) or float, it is a {}",
                    v.ty.name()
                ),
            );
        }
        Some(v) => Some((v.slot, v.ty)),
    };
    let (stmt_text, blur_text) = text_flow(&cx.out, &cx.blurs, cx.nslots as usize);
    let (rough, metal, height, alpha) = (
        get("rough", true)?,
        get("metal", true)?,
        get("height", true)?,
        get("alpha", true)?,
    );
    let comb = match cx.vars.get("comb") {
        None => None,
        Some(v) if v.ty != Ty::V2 => {
            return err(
                at("comb"),
                format!(
                    "output 'comb' must be a vec2 (where fur shells lean, e.g. comb = 0.5*strands(pos*40).dir), it is a {}{}",
                    v.ty.name(),
                    taken("comb")
                ),
            );
        }
        Some(v) => Some(v.slot),
    };
    let mut extras = vec![];
    for (i, x) in EXTRAS.iter().enumerate() {
        let Some(v) = cx.vars.get(x.name) else {
            continue;
        };
        let ok = if x.color {
            matches!(v.ty, Ty::F | Ty::V3)
        } else {
            v.ty == Ty::F
        };
        if !ok {
            return err(
                at(x.name),
                format!(
                    "output '{}' must be {}, it is a {}{}",
                    x.name,
                    if x.color { "rgb or float" } else { "a float" },
                    v.ty.name(),
                    taken(x.name)
                ),
            );
        }
        extras.push((i, v.slot, v.ty));
    }
    let roots: Vec<u16> = [Some(base.0), rough, metal, height, alpha, emit.map(|e| e.0)]
        .into_iter()
        .flatten()
        .chain(extras.iter().map(|e| e.1))
        .chain(comb)
        .collect();
    let lazy = lazy_slots(&cx.out, &cx.blurs, &roots, cx.nslots as usize);
    let pass_need = lazy::pass_needs(&cx.out, &cx.blurs, cx.nslots as usize);
    let mut warnings = unread_outputs(&cx);
    for &(i, slot, _) in &extras {
        if cx.read.contains(&slot) {
            let n = EXTRAS[i].name;
            warnings.push(format!(
                "line {}: '{n}' is an output (a material layer) and is also read: if it is a helper, rename it",
                at(n)
            ));
        }
    }
    warnings.extend(cx.warn.iter().cloned());
    let mut slot_stmt = vec![u32::MAX; cx.nslots as usize];
    for (k, (s, _)) in cx.out.iter().enumerate() {
        slot_stmt[*s as usize] = k as u32;
    }
    Ok(Compiled {
        warnings,
        extras,
        comb,
        rough,
        metal,
        height,
        alpha,
        emit,
        lazy,
        slot_stmt,
        pass_need,
        base,
        stmts: cx.out,
        nslots: cx.nslots as usize,
        blurs: cx.blurs,
        size: p.size,
        tile: p.tile,
        wrap: p.wrap,
        aa: p.aa,
        // `depth` for the default 0.5 m tile; the bake sets it again from the real one
        bump: if p.depth > 0.0 { p.depth / (0.03 * 0.5) } else { p.bump },
        depth: p.depth,
        look: p.look,
        work: cx.work,
        uses_face: cx.used[0],
        uses_mesh: cx.mesh,
        uses_aspect: cx.used[1],
        uses_color: cx.used[2] || p.params.iter().any(|q| q.name == "color"),
        has_text: cx.has_text,
        text_min: Arc::new(AtomicU32::new(f32::INFINITY.to_bits())),
        stmt_text,
        blur_text,
    })
}

fn pure_const(n: &N) -> bool {
    match n {
        N::Const(_) => true,
        N::Slot(_)
        | N::Uv
        | N::Pos(_)
        | N::Mesh(..)
        | N::Noise(..)
        | N::Brick(..)
        | N::Warp(..)
        | N::Gauss(_)
        | N::Bayer(_)
        | N::Text(_)
        | N::Blur(..) => false,
        N::Sel(i, o, _) => pure_const(i) && o.iter().all(|x| pure_const(&x.0)),
        N::Un(_, a, _)
        | N::Swz(a, ..)
        | N::Length(a, _)
        | N::Lum(a)
        | N::Hash(a, ..)
        | N::Stripes(a, ..) => pure_const(a),
        N::Bi(_, a, b, ..) | N::Dot(a, b, _) => pure_const(a) && pure_const(b),
        N::Tri(_, a, ..) => a.iter().all(pure_const),
        N::Gather(v) => v.iter().all(|x| pure_const(&x.0)),
        // an automatic edge depends on the resolution (folding renders at res 1)
        N::Sd(s) => {
            !(matches!(s.f, Sd::Fill | Sd::Stroke) && s.soft.is_none())
                && s.a.iter().all(pure_const)
        }
    }
}
