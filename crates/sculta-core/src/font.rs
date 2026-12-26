//! Pure-Rust TrueType (`.ttf`) and OpenType (`.otf`) glyph outline extraction
//! and watertight 3D extrusion for `text3d(..., font=...)`.

use crate::boolean::{boolean_op, check_overlapping_components, BoolOp, OverlapCheck};
use crate::curves::{make_extrude_2d_with_holes_budgeted, pt_in_poly_2d, ExtrudeBudget};
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

const MAX_CURVE_SUBDIV_DEPTH: u8 = 5;

// A font file can describe glyphs far more complex than any real lettering, and the
// containment pass and ear clipping slow down faster than linearly with points, so a
// hostile font could stall a call for hours. Real glyphs stay well under these.
const MAX_GLYPH_POINTS: usize = 2_048;
const MAX_GLYPH_CONTOURS: usize = 128;
const MAX_TEXT_POINTS: usize = 32_768;
/// The most glyphs that one glyph may be put together from, however deep they nest.
const MAX_GLYPH_PARTS: usize = 4_096;

/// A glyph's closed outlines, in font units.
type Contours = Vec<Vec<(f64, f64)>>;

/// The tables that say which glyphs a glyph is put together from.
struct GlyphParts<'a> {
    glyf: &'a [u8],
    loca: &'a [u8],
    long_offsets: bool,
}

impl<'a> GlyphParts<'a> {
    fn new(face: &ttf_parser::Face<'a>) -> Option<Self> {
        let raw = face.raw_face();
        // ttf-parser uses the last table of a name.
        let table = |tag: &[u8; 4]| {
            let tag = ttf_parser::Tag::from_bytes(tag);
            let record = raw.table_records.into_iter().filter(|r| r.tag == tag).last()?;
            let start = usize::try_from(record.offset).ok()?;
            raw.data.get(start..start.checked_add(usize::try_from(record.length).ok()?)?)
        };
        let long_offsets = face.tables().head.index_to_location_format == ttf_parser::head::IndexToLocationFormat::Long;
        Some(Self { glyf: table(b"glyf")?, loca: table(b"loca")?, long_offsets })
    }

    fn data(&self, glyph: u16) -> Option<&'a [u8]> {
        let glyph = usize::from(glyph);
        let offset = |i: usize| {
            if self.long_offsets {
                let b = self.loca.get(4 * i..4 * i + 4)?;
                usize::try_from(u32::from_be_bytes(b.try_into().ok()?)).ok()
            } else {
                Some(2 * usize::from(u16_at(self.loca, 2 * i)?))
            }
        };
        self.glyf.get(offset(glyph)?..offset(glyph + 1)?)
    }

    /// Whether `glyph` and all it is put together from, counted each time it is drawn, fit in `left`.
    fn fit(&self, glyph: u16, depth: u8, left: &mut usize) -> bool {
        /// ttf-parser draws nothing deeper than this.
        const MAX_DEPTH: u8 = 32;
        if depth >= MAX_DEPTH {
            return true;
        }
        if *left == 0 {
            return false;
        }
        *left -= 1;
        let Some(data) = self.data(glyph) else { return true };
        // A negative contour count marks a glyph made of others; the list follows its bounds.
        if u16_at(data, 0).is_none_or(|n| n < 0x8000) {
            return true;
        }
        let mut at = 10;
        while let (Some(flags), Some(part)) = (u16_at(data, at), u16_at(data, at + 2)) {
            if !self.fit(part, depth + 1, left) {
                return false;
            }
            let has = |bit: u16| flags & bit != 0;
            at += 4;
            if has(0x0002) {
                at += if has(0x0001) { 4 } else { 2 };
            }
            if has(0x0080) {
                at += 8;
            } else if has(0x0040) {
                at += 4;
            } else if has(0x0008) {
                at += 2;
            }
            if !has(0x0020) {
                break;
            }
        }
        true
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let b = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

struct GlyphOutlineCollector {
    contours: Vec<Vec<(f64, f64)>>,
    current: Vec<(f64, f64)>,
    last: (f64, f64),
    tol: f64,
    /// Every point offered, kept or not, so a glyph over the cap is seen as one.
    points: usize,
}

impl GlyphOutlineCollector {
    fn new(tol: f64) -> Self {
        Self {
            contours: Vec::new(),
            current: Vec::new(),
            last: (0.0, 0.0),
            tol,
            points: 0,
        }
    }

    /// Past the cap, points are counted but not stored, so memory stays bounded.
    fn push_point(&mut self, p: (f64, f64)) {
        self.points += 1;
        if self.points <= MAX_GLYPH_POINTS {
            self.current.push(p);
        }
    }

    fn finish_current(&mut self) {
        if self.current.len() >= 3 {
            let contour = std::mem::take(&mut self.current);
            self.contours.push(contour);
        } else {
            self.current.clear();
        }
    }

    fn flatten_quad(&mut self, p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), depth: u8) {
        // Max deviation of a quadratic Bezier from its chord p0..p2 is
        // 0.5 * dist(p1, midpoint(p0, p2)).
        let mx = 0.5 * (p0.0 + p2.0);
        let my = 0.5 * (p0.1 + p2.1);
        let dx = p1.0 - mx;
        let dy = p1.1 - my;
        if depth >= MAX_CURVE_SUBDIV_DEPTH || (dx * dx + dy * dy) <= (2.0 * self.tol) * (2.0 * self.tol)
        {
            self.push_point(p2);
            return;
        }
        let p01 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
        let p12 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
        let mid = (0.5 * (p01.0 + p12.0), 0.5 * (p01.1 + p12.1));
        self.flatten_quad(p0, p01, mid, depth + 1);
        self.flatten_quad(mid, p12, p2, depth + 1);
    }

    fn flatten_cubic(
        &mut self,
        p0: (f64, f64),
        p1: (f64, f64),
        p2: (f64, f64),
        p3: (f64, f64),
        depth: u8,
    ) {
        let d1 = point_to_line_dist_sq(p1, p0, p3);
        let d2 = point_to_line_dist_sq(p2, p0, p3);
        let tol_sq = self.tol * self.tol;
        if depth >= MAX_CURVE_SUBDIV_DEPTH || d1.max(d2) <= tol_sq {
            self.push_point(p3);
            return;
        }
        let p01 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
        let p12 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
        let p23 = (0.5 * (p2.0 + p3.0), 0.5 * (p2.1 + p3.1));
        let p012 = (0.5 * (p01.0 + p12.0), 0.5 * (p01.1 + p12.1));
        let p123 = (0.5 * (p12.0 + p23.0), 0.5 * (p12.1 + p23.1));
        let mid = (0.5 * (p012.0 + p123.0), 0.5 * (p012.1 + p123.1));
        self.flatten_cubic(p0, p01, p012, mid, depth + 1);
        self.flatten_cubic(mid, p123, p23, p3, depth + 1);
    }
}

impl ttf_parser::OutlineBuilder for GlyphOutlineCollector {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish_current();
        let p = (f64::from(x), f64::from(y));
        self.push_point(p);
        self.last = p;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = (f64::from(x), f64::from(y));
        self.push_point(p);
        self.last = p;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p0 = self.last;
        let p1 = (f64::from(x1), f64::from(y1));
        let p2 = (f64::from(x), f64::from(y));
        self.flatten_quad(p0, p1, p2, 0);
        self.last = p2;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = self.last;
        let p1 = (f64::from(x1), f64::from(y1));
        let p2 = (f64::from(x2), f64::from(y2));
        let p3 = (f64::from(x), f64::from(y));
        self.flatten_cubic(p0, p1, p2, p3, 0);
        self.last = p3;
    }

    fn close(&mut self) {
        self.finish_current();
    }
}

fn point_to_line_dist_sq(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let abx = b.0 - a.0;
    let aby = b.1 - a.1;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-18 {
        let dx = p.0 - a.0;
        let dy = p.1 - a.1;
        return dx * dx + dy * dy;
    }
    let cross = (p.0 - a.0) * aby - (p.1 - a.1) * abx;
    (cross * cross) / len_sq
}

fn signed_area_2d(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[(i + 1) % n];
        sum += x0 * y1 - x1 * y0;
    }
    0.5 * sum
}

fn clean_contour(raw: &[(f64, f64)], eps: f64, min_area: f64) -> Option<Vec<(f64, f64)>> {
    let eps_sq = eps * eps;
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(raw.len());
    for &p in raw {
        if !p.0.is_finite() || !p.1.is_finite() {
            continue;
        }
        if let Some(&prev) = pts.last() {
            let dx = p.0 - prev.0;
            let dy = p.1 - prev.1;
            if dx * dx + dy * dy <= eps_sq {
                continue;
            }
        }
        pts.push(p);
    }
    while pts.len() >= 2 {
        let first = pts[0];
        let last = pts[pts.len() - 1];
        let dx = last.0 - first.0;
        let dy = last.1 - first.1;
        if dx * dx + dy * dy <= eps_sq {
            pts.pop();
        } else {
            break;
        }
    }
    if pts.len() < 3 {
        return None;
    }

    // Remove near-collinear forward vertices to prevent zero-area ear-clipping triangles.
    let col_tol = eps * 0.25;
    let mut simplified: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
    let n = pts.len();
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let curr = pts[i];
        let next = pts[(i + 1) % n];
        let v1x = curr.0 - prev.0;
        let v1y = curr.1 - prev.1;
        let v2x = next.0 - curr.0;
        let v2y = next.1 - curr.1;
        let dot = v1x * v2x + v1y * v2y;
        if dot > 0.0 && point_to_line_dist_sq(curr, prev, next) <= col_tol * col_tol {
            continue;
        }
        simplified.push(curr);
    }

    if simplified.len() < 3 || signed_area_2d(&simplified).abs() < min_area {
        return None;
    }
    Some(simplified)
}

/// Find a sample point on a contour for containment testing.
/// Prefers the midpoint of the longest edge nudged slightly inward so shared vertices
/// between contours don't trip ray-casting boundary cases.
fn contour_sample_point(pts: &[(f64, f64)]) -> (f64, f64) {
    let n = pts.len();
    let area = signed_area_2d(pts);
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut best_i = 0usize;
    let mut best_len_sq = -1.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len_sq = dx * dx + dy * dy;
        if len_sq > best_len_sq {
            best_len_sq = len_sq;
            best_i = i;
        }
    }
    let a = pts[best_i];
    let b = pts[(best_i + 1) % n];
    let mx = 0.5 * (a.0 + b.0);
    let my = 0.5 * (a.1 + b.1);
    let len = best_len_sq.sqrt();
    if len > 1e-12 {
        // For CCW (sign > 0), inward normal is (-dy, dx) / len; for CW, (dy, -dx) / len.
        let nx = sign * (-(b.1 - a.1)) / len;
        let ny = sign * (b.0 - a.0) / len;
        let nudge = (len * 1e-4).min(1e-2);
        let candidate = (mx + nx * nudge, my + ny * nudge);
        if pt_in_poly_2d(candidate, pts) {
            return candidate;
        }
    }
    pts[0]
}

/// The OpenType script of a letter, for choosing kerning lookups as HarfBuzz does;
/// `None` for a character every script shares (digits, spaces, punctuation, marks and
/// Common letters such as µ or ℓ), which takes its neighbour's. A letter of a script
/// not listed here gets `DFLT`, so two such scripts side by side count as one.
fn ot_script(ch: char) -> Option<ttf_parser::Tag> {
    let tag: &[u8; 4] = match u32::from(ch) {
        // Common or inherited inside the blocks below.
        0xB5 | 0x2B9..=0x2DF | 0x2E5..=0x2FF | 0x345 | 0x374 | 0x37E | 0x385 | 0x387 => {
            return None
        }
        0x60C | 0x61B | 0x61F | 0x640 | 0xE3F | 0x10FB | 0x3006 => return None,
        0x3099..=0x309C | 0x30A0 | 0x30FB | 0x30FC | 0xFEFF | 0xFF70 | 0xFF9E | 0xFF9F => {
            return None
        }
        0x2100..=0x214F => return None,
        0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2B8 => {
            b"latn"
        }
        0x2E0..=0x2E4 => b"latn",
        0x1D26..=0x1D2A | 0x1D5D..=0x1D61 | 0x1D66..=0x1D6A | 0x1DBF => b"grek",
        0x1D2B | 0x1D78 => b"cyrl",
        0x1D00..=0x1DBE | 0x1E00..=0x1EFF | 0x2071 | 0x207F | 0x2090..=0x209C => b"latn",
        0x2160..=0x2188 | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xAB30..=0xAB6F => b"latn",
        0xFB00..=0xFB06 | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A => b"latn",
        0x3E2..=0x3EF | 0x2C80..=0x2CFF => b"copt",
        0x370..=0x3FF | 0x1F00..=0x1FFF => b"grek",
        0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => b"cyrl",
        0x530..=0x58F | 0xFB13..=0xFB17 => b"armn",
        0x590..=0x5FF | 0xFB1D..=0xFB4F => b"hebr",
        0x600..=0x6FF | 0x750..=0x77F | 0x8A0..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFC => {
            b"arab"
        }
        0xE00..=0xE7F => b"thai",
        0x10A0..=0x10FF | 0x1C90..=0x1CBF | 0x2D00..=0x2D2F => b"geor",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => b"hang",
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => b"kana",
        0x2E80..=0x2FDF | 0x3005..=0x3007 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF => b"hani",
        0xF900..=0xFAFF | 0x20000..=0x3FFFF => b"hani",
        _ if ch.is_alphabetic() => b"DFLT",
        _ => return None,
    };
    Some(ttf_parser::Tag::from_bytes(tag))
}

/// Each character's script, with shared characters taking the script before them, or
/// after them at the start of the text, as a shaping client splits text into runs.
fn text_scripts(chars: &[char]) -> Vec<ttf_parser::Tag> {
    let own: Vec<Option<ttf_parser::Tag>> = chars.iter().map(|&c| ot_script(c)).collect();
    let first = own
        .iter()
        .flatten()
        .next()
        .copied()
        .unwrap_or(ttf_parser::Tag::from_bytes(b"DFLT"));
    let mut last = first;
    own.iter()
        .map(|s| {
            last = s.unwrap_or(last);
            last
        })
        .collect()
}

// A crafted GPOS can name 65,535 lookups of 65,535 subtables each from a few hundred
// kilobytes, so kerning one text is allowed this many steps (a feature or lookup
// index read, or a subtable tried). Real fonts use a few thousand.
const MAX_KERN_STEPS: usize = 200_000;

fn be16(data: &[u8], at: usize) -> Option<usize> {
    let b = data.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
}

fn be32(data: &[u8], at: usize) -> Option<usize> {
    let b = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok()
}

/// One GPOS kern lookup: the subtables (by index) safe to hand to ttf-parser, each
/// with whether it changes the second glyph (then HarfBuzz uses that glyph up for
/// this lookup, so it does not start the next pair).
struct PairLookup<'a> {
    lookup: ttf_parser::opentype_layout::Lookup<'a>,
    subtables: Vec<(u16, bool)>,
}

/// Reads lookup `index` of the raw GPOS table and keeps its pair-adjustment
/// subtables, directly (type 2) or through an extension (type 9) naming type 2.
/// ttf-parser 0.25 follows an extension naming another extension without end, so
/// this check comes before any subtable reaches it. A class matrix too big for the
/// table is dropped too (its size overflows on 32-bit targets). `None` when the
/// lookup is not a pair lookup or the work budget runs out.
fn vet_pair_lookup(gpos: &[u8], index: u16, steps: &mut usize) -> Option<Vec<(u16, bool)>> {
    let list = be16(gpos, 8)?;
    let lookup = list + be16(gpos, list + 2 + 2 * usize::from(index))?;
    let kind = be16(gpos, lookup)?;
    if kind != 2 && kind != 9 {
        return None;
    }
    let count = be16(gpos, lookup + 4)?;
    let mut kept = Vec::new();
    for i in 0..count {
        *steps = steps.checked_sub(1)?;
        let Some(mut sub) = be16(gpos, lookup + 6 + 2 * i).map(|o| lookup + o) else {
            continue;
        };
        if kind == 9 {
            if be16(gpos, sub) != Some(1) || be16(gpos, sub + 2) != Some(2) {
                continue;
            }
            let Some(target) = be32(gpos, sub + 4)
                .and_then(|o| sub.checked_add(o))
                .filter(|&t| t < gpos.len())
            else {
                continue;
            };
            sub = target;
        }
        let (Some(format), Some(vf1), Some(vf2)) =
            (be16(gpos, sub), be16(gpos, sub + 4), be16(gpos, sub + 6))
        else {
            continue;
        };
        if format == 2 {
            let (Some(c1), Some(c2)) = (be16(gpos, sub + 12), be16(gpos, sub + 14)) else {
                continue;
            };
            let record = 2 * ((vf1 & 0xFF).count_ones() + (vf2 & 0xFF).count_ones()) as u64;
            let matrix = (c1 as u64) * (c2 as u64) * record;
            if (sub as u64) + 16 + matrix > gpos.len() as u64 {
                continue;
            }
        }
        // i < count <= u16::MAX.
        kept.push((i as u16, vf2 != 0));
    }
    Some(kept)
}

/// The lookups of the font's GPOS `kern` feature for `script` (else `DFLT`, `dflt`,
/// then Latin, as HarfBuzz falls back) and its default language, in lookup order.
/// `None` when that script has no `kern` feature, so the legacy `kern` table
/// applies instead; empty when the work budget runs out.
fn gpos_kern_lookups<'a>(
    face: &ttf_parser::Face<'a>,
    script: ttf_parser::Tag,
    steps: &mut usize,
) -> Option<Vec<PairLookup<'a>>> {
    let gpos = face.tables().gpos?;
    // ttf-parser parses the last GPOS record, while `table` may find another: with more
    // than one the vetted bytes might not be the parsed ones, so GPOS is not used.
    let gpos_tag = ttf_parser::Tag::from_bytes(b"GPOS");
    // The one GPOS record's bytes, sliced as ttf-parser slices them (a binary search
    // by tag can miss it in a directory not sorted by tag).
    let raw_face = face.raw_face();
    let mut records = raw_face.table_records.into_iter().filter(|r| r.tag == gpos_tag);
    let (Some(record), None) = (records.next(), records.next()) else {
        return None;
    };
    let start = usize::try_from(record.offset).ok()?;
    let end = start.checked_add(usize::try_from(record.length).ok()?)?;
    let raw = raw_face.data.get(start..end)?;
    let kern = ttf_parser::Tag::from_bytes(b"kern");
    let lang = [b"DFLT", b"dflt", b"latn"]
        .iter()
        .fold(gpos.scripts.find(script), |found, t| {
            found.or_else(|| gpos.scripts.find(ttf_parser::Tag::from_bytes(t)))
        })?
        .default_language?;
    // Seen-sets, so a feature or lookup named many times is read once.
    let mut feature_seen = vec![false; 1 << 16];
    let mut lookup_seen = vec![false; 1 << 16];
    let mut has_kern = false;
    for fi in lang.feature_indices {
        let Some(left) = steps.checked_sub(1) else {
            return Some(Vec::new());
        };
        *steps = left;
        if std::mem::replace(&mut feature_seen[usize::from(fi)], true) {
            continue;
        }
        let Some(f) = gpos.features.get(fi).filter(|f| f.tag == kern) else {
            continue;
        };
        has_kern = true;
        for li in f.lookup_indices {
            let Some(left) = steps.checked_sub(1) else {
                return Some(Vec::new());
            };
            *steps = left;
            lookup_seen[usize::from(li)] = true;
        }
    }
    if !has_kern {
        return None;
    }
    let mut lookups = Vec::new();
    for li in (0..=u16::MAX).filter(|&i| lookup_seen[usize::from(i)]) {
        if *steps == 0 {
            return Some(Vec::new());
        }
        if let (Some(lookup), Some(subtables)) = (gpos.lookups.get(li), vet_pair_lookup(raw, li, steps)) {
            if !subtables.is_empty() {
                lookups.push(PairLookup { lookup, subtables });
            }
        }
    }
    Some(lookups)
}

/// The first subtable of a pair lookup that applies to `left` then `right`, as
/// HarfBuzz picks it: a glyph-pair subtable applies when it lists the pair, a class
/// subtable whenever it covers `left` and both classes fall in its matrix; one that
/// fails to parse is skipped. With whether it uses up `right`.
fn gpos_pair_values<'a>(
    pair_lookup: &PairLookup<'a>,
    left: ttf_parser::GlyphId,
    right: ttf_parser::GlyphId,
    steps: &mut usize,
) -> Option<(
    ttf_parser::gpos::ValueRecord<'a>,
    ttf_parser::gpos::ValueRecord<'a>,
    bool,
)> {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    for &(i, uses_right) in &pair_lookup.subtables {
        *steps = steps.checked_sub(1)?;
        let Some(PositioningSubtable::Pair(pair)) = pair_lookup.lookup.subtables.get(i) else {
            continue;
        };
        let found = match pair {
            PairAdjustment::Format1 { coverage, sets } => coverage
                .get(left)
                .and_then(|i| sets.get(i))
                .and_then(|set| set.get(right)),
            PairAdjustment::Format2 {
                coverage,
                classes,
                matrix,
            } => coverage
                .contains(left)
                .then(|| matrix.get((classes.0.get(left), classes.1.get(right))))
                .flatten(),
        };
        if let Some((first, second)) = found {
            return Some((first, second, uses_right));
        }
    }
    None
}

/// A face's kerning, read pair by pair along one text: each script's GPOS lookups are
/// found once, and the whole text shares one work budget, past which it stops.
///
/// Horizontal kerning only: the change to the left glyph's advance and to the right
/// glyph's advance, in font units. The script's GPOS `kern` lookups win; the legacy
/// `kern` table is read only when there are none, as HarfBuzz does. Not applied:
/// placement offsets, device (size or variation) deltas, and lookup flags, so a
/// combining mark between two letters stops them kerning.
struct Kerning<'a> {
    face: &'a ttf_parser::Face<'a>,
    by_script: Vec<(ttf_parser::Tag, Option<Vec<PairLookup<'a>>>)>,
    /// For the previous pair's script, the lookups that used up its right glyph.
    used_right: Vec<bool>,
    steps: usize,
}

impl<'a> Kerning<'a> {
    fn new(face: &'a ttf_parser::Face<'a>) -> Self {
        Self {
            face,
            by_script: Vec::new(),
            used_right: Vec::new(),
            steps: MAX_KERN_STEPS,
        }
    }

    /// The next pair is not joined to the last one (a gap or a change of script).
    fn break_chain(&mut self) {
        self.used_right.clear();
    }

    fn pair(
        &mut self,
        script: ttf_parser::Tag,
        left: ttf_parser::GlyphId,
        right: ttf_parser::GlyphId,
    ) -> (f64, f64) {
        if self.steps == 0 {
            return (0.0, 0.0);
        }
        let i = match self.by_script.iter().position(|(t, _)| *t == script) {
            Some(i) => i,
            None => {
                let lookups = gpos_kern_lookups(self.face, script, &mut self.steps);
                self.by_script.push((script, lookups));
                self.by_script.len() - 1
            }
        };
        let Some(lookups) = &self.by_script[i].1 else {
            self.used_right.clear();
            return (legacy_kerning(self.face, left, right), 0.0);
        };
        let mut delta = (0.0, 0.0);
        let mut used = vec![false; lookups.len()];
        for (j, pair_lookup) in lookups.iter().enumerate() {
            if self.used_right.get(j) == Some(&true) {
                continue;
            }
            if let Some((first, second, uses_right)) =
                gpos_pair_values(pair_lookup, left, right, &mut self.steps)
            {
                delta.0 += f64::from(first.x_advance);
                delta.1 += f64::from(second.x_advance);
                used[j] = uses_right;
            }
        }
        self.used_right = used;
        delta
    }
}

/// Horizontal kerning from the legacy `kern` table, in font units.
fn legacy_kerning(
    face: &ttf_parser::Face<'_>,
    left: ttf_parser::GlyphId,
    right: ttf_parser::GlyphId,
) -> f64 {
    let Some(kern) = face.tables().kern else {
        return 0.0;
    };
    let mut delta = 0.0;
    for sub in kern.subtables {
        if sub.horizontal && !sub.variable {
            if let Some(val) = sub.glyphs_kerning(left, right) {
                delta += f64::from(val);
            }
        }
    }
    delta
}

/// Draw glyph `gid` into `out`; false if it is blank. `Face::outline_glyph` alone cannot
/// tell a blank CFF glyph from one it gave up on, which would leave a gap in the text.
fn outline_glyph(
    face: &ttf_parser::Face<'_>,
    gid: ttf_parser::GlyphId,
    out: &mut GlyphOutlineCollector,
) -> Result<bool, ttf_parser::CFFError> {
    let tables = face.tables();
    let drawn = match (&tables.glyf, &tables.cff, &tables.cff2) {
        (None, Some(cff), _) => cff.outline(gid, out),
        (None, None, Some(cff2)) => cff2.outline(face.variation_coordinates(), gid, out),
        _ => return Ok(face.outline_glyph(gid, out).is_some()),
    };
    match drawn {
        Ok(_) => Ok(true),
        Err(ttf_parser::CFFError::ZeroBBox) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Watertight 3D extruded typography from a TrueType (`.ttf`) or OpenType (`.otf`) font,
/// centered in XY and resting on `z in [0, depth]`.
pub fn make_text_3d_with_font(
    text: &str,
    height: f64,
    depth: f64,
    font_bytes: &[u8],
    op_id: u32,
) -> Result<PolyMesh, String> {
    if text.trim().is_empty() {
        return Err("text3d requires non-empty text".into());
    }
    if text.chars().count() > 64 {
        return Err("text3d exceeds maximum of 64 characters".into());
    }
    if !height.is_finite() || !depth.is_finite() || height <= 1e-5 || depth <= 1e-5 {
        return Err("text3d height and depth must be positive".into());
    }

    let face = ttf_parser::Face::parse(font_bytes, 0)
        .map_err(|e| format!("text3d: failed to parse font: {e}"))?;

    let upem = f64::from(face.units_per_em()).max(1.0);

    // Reference cap height so `height` matches the visual height of capital letters
    // (consistent with the built-in 5x7 font).
    let ref_h = face
        .capital_height()
        .filter(|&h| h > 0)
        .map(f64::from)
        .or_else(|| {
            let gid = face.glyph_index('H')?;
            let bb = face.glyph_bounding_box(gid)?;
            let h = i32::from(bb.y_max) - i32::from(bb.y_min);
            (h > 0).then_some(f64::from(h))
        })
        .or_else(|| {
            let asc = face.ascender();
            (asc > 0).then_some(f64::from(asc))
        })
        .unwrap_or(upem);
    let scale = height / ref_h;

    let chars: Vec<char> = text.chars().collect();
    let mut missing: Vec<char> = Vec::new();
    let mut glyph_ids: Vec<Option<ttf_parser::GlyphId>> = Vec::with_capacity(chars.len());
    for &ch in &chars {
        if ch.is_whitespace() {
            glyph_ids.push(face.glyph_index(ch));
            continue;
        }
        match face.glyph_index(ch) {
            Some(gid) if gid.0 != 0 => glyph_ids.push(Some(gid)),
            _ => {
                if !missing.contains(&ch) {
                    missing.push(ch);
                }
                glyph_ids.push(None);
            }
        }
    }
    if !missing.is_empty() {
        let list: Vec<String> = missing
            .iter()
            .map(|c| {
                if c.is_control() {
                    format!("'{}'", c.escape_default())
                } else {
                    format!("'{c}'")
                }
            })
            .collect();
        return Err(format!(
            "text3d: font does not contain glyph(s) for {}",
            list.join(" ")
        ));
    }

    let tol = upem * 0.003;
    let eps = upem * 1e-4;
    let min_area = upem * upem * 1e-7;

    let mut pieces: Vec<PolyMesh> = Vec::new();
    let mut cursor_x = 0.0_f64;
    let mut prev_gid: Option<ttf_parser::GlyphId> = None;
    let mut text_points = 0usize;
    let scripts = text_scripts(&chars);
    let mut kerning = Kerning::new(&face);
    let parts = GlyphParts::new(&face);
    // Untangling is done once per glyph and shares one budget across the text.
    let mut untangled_by_glyph: std::collections::HashMap<ttf_parser::GlyphId, Option<Contours>> =
        std::collections::HashMap::new();
    let mut untangle_steps = crate::nonzero::MAX_TEXT_STEPS;
    // A glyph left tangled may need extrude2d's retry at its crossings, and a degenerate
    // one its full hole-bridge search: one budget each across the text too, so many such
    // glyphs cannot add up to minutes.
    let mut extrude_budget = ExtrudeBudget::new(crate::nonzero::MAX_TEXT_STEPS);
    // The right glyph's own kerning change to its advance, added after it.
    let mut pending_advance = 0.0_f64;

    for (idx, &ch) in chars.iter().enumerate() {
        let gid_opt = glyph_ids[idx];
        // A pair across a change of script is two runs to a shaping client, so is not
        // kerned.
        let same_script = idx > 0 && scripts[idx - 1] == scripts[idx];
        if let (Some(prev), Some(curr), true) = (prev_gid, gid_opt, same_script) {
            let (left, right) = kerning.pair(scripts[idx], prev, curr);
            cursor_x += left;
            pending_advance = right;
        } else {
            kerning.break_chain();
        }

        if let Some(gid) = gid_opt {
            if !ch.is_whitespace() {
                if parts.as_ref().is_some_and(|p| !p.fit(gid.0, 0, &mut { MAX_GLYPH_PARTS })) {
                    return Err(format!(
                        "text3d: glyph '{ch}' is too complex (put together from over {MAX_GLYPH_PARTS} others)"
                    ));
                }
                let mut collector = GlyphOutlineCollector::new(tol);
                let drawn = outline_glyph(&face, gid, &mut collector).map_err(|e| match e {
                    ttf_parser::CFFError::TooManySteps => {
                        format!("text3d: glyph '{ch}' is too complex (too many drawing steps)")
                    }
                    _ => format!("text3d: glyph '{ch}' is damaged in this font ({e:?})"),
                })?;
                if drawn {
                    collector.finish_current();
                    text_points += collector.points;
                    if collector.points > MAX_GLYPH_POINTS
                        || collector.contours.len() > MAX_GLYPH_CONTOURS
                    {
                        return Err(format!(
                            "text3d: glyph '{ch}' is too complex (over {MAX_GLYPH_POINTS} outline points or {MAX_GLYPH_CONTOURS} contours)"
                        ));
                    }
                    if text_points > MAX_TEXT_POINTS {
                        return Err(format!(
                            "text3d: text is too complex for this font (over {MAX_TEXT_POINTS} outline points)"
                        ));
                    }
                    // The area filter waits until after untangling: a contour crossing
                    // itself can enclose real area with a signed area near zero (a bow-tie).
                    let mut contours: Vec<Vec<(f64, f64)>> = collector
                        .contours
                        .iter()
                        .filter_map(|c| clean_contour(c, eps, 0.0))
                        .collect();
                    // Contours that cross or overlap (a stroke curling over itself, a
                    // spike out and back) are redrawn as the boundary of what they fill.
                    let untangled = untangled_by_glyph.entry(gid).or_insert_with(|| {
                        crate::nonzero::untangle(&contours, upem * 1e-6, &mut untangle_steps)
                    });
                    contours = match untangled {
                        // Cuts add points and splits add loops: the caps hold for the
                        // untangled glyph too, since extruding it is what they bound.
                        Some(loops)
                            if loops.len() > MAX_GLYPH_CONTOURS
                                || loops.iter().map(Vec::len).sum::<usize>() > MAX_GLYPH_POINTS =>
                        {
                            return Err(format!(
                                "text3d: glyph '{ch}' is too complex (over {MAX_GLYPH_POINTS} outline points or {MAX_GLYPH_CONTOURS} contours)"
                            ));
                        }
                        Some(loops) => loops
                            .iter()
                            .filter_map(|c| clean_contour(c, eps, min_area))
                            .collect(),
                        None => contours
                            .into_iter()
                            .filter(|c| signed_area_2d(c).abs() >= min_area)
                            .collect(),
                    };
                    // Untangling can add points; the text cap bounds what is extruded.
                    let extruded: usize = contours.iter().map(Vec::len).sum();
                    text_points += extruded.saturating_sub(collector.points);
                    if text_points > MAX_TEXT_POINTS {
                        return Err(format!(
                            "text3d: text is too complex for this font (over {MAX_TEXT_POINTS} outline points)"
                        ));
                    }

                    if !contours.is_empty() {
                        extrude_glyph_contours(
                            &contours,
                            cursor_x,
                            scale,
                            depth,
                            op_id,
                            &mut pieces,
                            &mut extrude_budget,
                        )?;
                    }
                }
            }
            let adv = face
                .glyph_hor_advance(gid)
                .map(f64::from)
                .unwrap_or(upem * 0.25);
            cursor_x += adv + pending_advance;
            pending_advance = 0.0;
            prev_gid = Some(gid);
        } else {
            // Whitespace character without an explicit glyph entry.
            cursor_x += upem * 0.25;
            prev_gid = None;
        }
    }

    let mut out = PolyMesh::new();
    for piece in &pieces {
        out.append_mesh(piece);
    }
    if out.faces.is_empty() {
        return Err("text3d produced no visible glyphs".into());
    }

    let bb = out.aabb();
    if bb.is_valid() {
        let cx = 0.5 * (bb.min.x + bb.max.x);
        let cy = 0.5 * (bb.min.y + bb.max.y);
        out.translate(Vec3::new(-cx, -cy, 0.0));
    }
    out.tag_all_faces("text");
    Ok(out)
}

fn extrude_glyph_contours(
    contours: &[Vec<(f64, f64)>],
    cursor_x: f64,
    scale: f64,
    depth: f64,
    op_id: u32,
    pieces: &mut Vec<PolyMesh>,
    extrude_budget: &mut ExtrudeBudget,
) -> Result<(), String> {
    let n = contours.len();
    let signed: Vec<f64> = contours.iter().map(|c| signed_area_2d(c)).collect();
    let areas: Vec<f64> = signed.iter().map(|a| a.abs()).collect();
    let samples: Vec<(f64, f64)> = contours.iter().map(|c| contour_sample_point(c)).collect();

    // Classify contours by non-zero fill, which TrueType (CW outer) and OpenType/CFF
    // (CCW outer) fonts both use. Just inside contour i the winding is the other
    // contours' winding plus i's own: where that is non-zero the inside is filled, so i
    // is solid (a separate dot wound either way, a stroke crossing another, an island
    // in a counter); where it is zero, i is a hole. A contour is taken as simple, so
    // its winding at a point is its orientation if the point is inside, else 0.
    let winding_at = |p: (f64, f64), skip: usize| -> f64 {
        (0..n)
            .filter(|&j| j != skip && pt_in_poly_2d(p, &contours[j]))
            .map(|j| signed[j].signum())
            .sum()
    };
    let is_solid: Vec<bool> = (0..n)
        .map(|i| winding_at(samples[i], i) + signed[i].signum() != 0.0)
        .collect();

    // Each hole belongs to the smallest larger solid around it, so nested islands
    // (e.g. '©', '®', '◎') keep their own holes. A hole inside no solid cuts nothing.
    let mut parents: Vec<Option<usize>> = vec![None; n];
    for i in (0..n).filter(|&i| !is_solid[i]) {
        parents[i] = (0..n)
            .filter(|&j| {
                is_solid[j] && areas[j] > areas[i] && pt_in_poly_2d(samples[i], &contours[j])
            })
            .min_by(|&a, &b| areas[a].total_cmp(&areas[b]));
    }

    let transform = |pts: &[(f64, f64)]| -> Vec<(f64, f64)> {
        pts.iter()
            .map(|&(x, y)| ((x + cursor_x) * scale, y * scale))
            .collect()
    };

    for i in 0..n {
        if !is_solid[i] {
            continue;
        }
        let outer = transform(&contours[i]);
        let mut holes: Vec<Vec<(f64, f64)>> = Vec::new();
        for j in 0..n {
            if parents[j] == Some(i) {
                holes.push(transform(&contours[j]));
            }
        }
        let solid = make_extrude_2d_with_holes_budgeted(&outer, &holes, 0.0, depth, op_id, extrude_budget)?;
        add_glyph_solid(pieces, solid, op_id);
    }
    Ok(())
}

/// Adds `solid` to `pieces`, joining it with every piece it overlaps, so letters that
/// run into the next one (script fonts) and crossing strokes inside one letter become
/// one shell instead of overlapping shells.
fn add_glyph_solid(pieces: &mut Vec<PolyMesh>, mut solid: PolyMesh, op_id: u32) {
    let mut bb = solid.aabb();
    let mut i = 0;
    while i < pieces.len() {
        if pieces[i].aabb().overlaps(&bb, 0.0) {
            if let Some(joined) = join_if_overlapping(&pieces[i], &solid, op_id) {
                pieces.swap_remove(i);
                solid = joined;
                bb = solid.aabb();
                // The grown bounds may now meet a piece already passed.
                i = 0;
                continue;
            }
        }
        i += 1;
    }
    pieces.push(solid);
}

/// The union of two glyph solids that really overlap, if it comes out watertight.
/// Solids that only touch, or whose union fails or leaks, stay separate shells, as
/// before glyphs were joined; the scene's overlap check still reports a real overlap.
fn join_if_overlapping(a: &PolyMesh, b: &PolyMesh, op_id: u32) -> Option<PolyMesh> {
    let mut both = a.clone();
    both.append_mesh(b);
    if check_overlapping_components(&both) != OverlapCheck::Overlap {
        return None;
    }
    let joined = boolean_op(a, b, BoolOp::Union, None, op_id).ok()?;
    MeshInvariants::compute(&joined)
        .watertight
        .then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glyph_made_of_too_many_others_is_counted_out() {
        // Glyph 0 is empty; each later one draws the one before it twice.
        let twice = |part: u16| {
            let mut data = vec![0u8; 10];
            data[0] = 0xFF;
            for flags in [0x0022u16, 0x0002] {
                data.extend_from_slice(&flags.to_be_bytes());
                data.extend_from_slice(&part.to_be_bytes());
                data.extend_from_slice(&[1, 1]);
            }
            data
        };
        let glyphs: Vec<Vec<u8>> = (0..31).map(|g| if g == 0 { vec![0u8; 10] } else { twice(g - 1) }).collect();
        let ends = |g: usize| glyphs[..g].iter().map(Vec::len).sum::<usize>();
        let loca: Vec<u8> = (0..=31).flat_map(|g| ((ends(g) / 2) as u16).to_be_bytes()).collect();
        let glyf = glyphs.concat();
        let parts = GlyphParts { glyf: &glyf, loca: &loca, long_offsets: false };
        let drawn = |glyph: u16| {
            let mut left = MAX_GLYPH_PARTS;
            parts.fit(glyph, 0, &mut left).then_some(MAX_GLYPH_PARTS - left)
        };
        assert_eq!((drawn(0), drawn(1), drawn(3)), (Some(1), Some(3), Some(15)));
        assert_eq!(drawn(30), None);
    }

    fn script(ch: char) -> Option<[u8; 4]> {
        ot_script(ch).map(|t| t.to_bytes())
    }

    #[test]
    fn shared_letters_take_their_neighbours_script() {
        for ch in ['µ', 'ℓ', 'ℕ', 'ー', '・', '1', ' ', '.', '\u{301}', '\u{345}', ';', '·', '\u{FEFF}', '〆', '゠', '฿'] {
            assert_eq!(script(ch), None, "{ch:?} should be shared");
        }
        assert_eq!(script('々'), Some(*b"hani"));
        assert_eq!(script('\u{20000}'), Some(*b"hani"));
        assert_eq!(script('ᴀ'), Some(*b"latn"));
        assert_eq!(script('ﬁ'), Some(*b"latn"));
        assert_eq!(script('ϣ'), Some(*b"copt"));
        assert_eq!(script('ⲁ'), Some(*b"copt"));
        assert_eq!(script('ᴦ'), Some(*b"grek"));
        assert_eq!(script('ᴫ'), Some(*b"cyrl"));
        assert_eq!(script('ˠ'), Some(*b"latn"));
        assert_eq!(script('Ж'), Some(*b"cyrl"));
        assert_eq!(script('ﺍ'), Some(*b"arab"));
        let tags: Vec<[u8; 4]> = text_scripts(&['1', 'µ', 'm', ' ', 'Ж'])
            .iter()
            .map(|t| t.to_bytes())
            .collect();
        assert_eq!(tags, [*b"latn", *b"latn", *b"latn", *b"latn", *b"cyrl"]);
    }
}
