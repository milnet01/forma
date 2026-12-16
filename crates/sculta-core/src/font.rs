//! Pure-Rust TrueType (`.ttf`) and OpenType (`.otf`) glyph outline extraction
//! and watertight 3D extrusion for `text3d(..., font=...)`.

use crate::boolean::{boolean_op, check_overlapping_components, BoolOp, OverlapCheck};
use crate::curves::{make_extrude_2d_with_holes, pt_in_poly_2d};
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
/// `None` for a character every script shares (digits, spaces, punctuation), which
/// takes its neighbour's. A letter of a script not listed here gets `DFLT`.
fn ot_script(ch: char) -> Option<ttf_parser::Tag> {
    let tag: &[u8; 4] = match u32::from(ch) {
        0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2AF => {
            b"latn"
        }
        0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A => {
            b"latn"
        }
        0x370..=0x3FF | 0x1F00..=0x1FFF => b"grek",
        0x400..=0x52F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => b"cyrl",
        0x530..=0x58F => b"armn",
        0x590..=0x5FF => b"hebr",
        0x600..=0x6FF | 0x750..=0x77F => b"arab",
        0xE00..=0xE7F => b"thai",
        0x10A0..=0x10FF => b"geor",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => b"hang",
        0x3040..=0x30FF => b"kana",
        0x3400..=0x4DBF | 0x4E00..=0x9FFF => b"hani",
        _ if ch.is_alphabetic() => b"DFLT",
        _ => return None,
    };
    Some(ttf_parser::Tag::from_bytes(tag))
}

/// Each character's script, with shared characters taking the script before them, or
/// after them at the start of the text (HarfBuzz's run splitting).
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

/// The lookups of the font's GPOS `kern` feature for `script` (else `DFLT`, else
/// Latin, as HarfBuzz falls back) and its default language. `None` when that script
/// has no `kern` feature, so the legacy `kern` table applies instead.
fn gpos_kern_lookups<'a>(
    face: &ttf_parser::Face<'a>,
    script: ttf_parser::Tag,
) -> Option<Vec<ttf_parser::opentype_layout::Lookup<'a>>> {
    let gpos = face.tables().gpos?;
    let kern = ttf_parser::Tag::from_bytes(b"kern");
    let lang = gpos
        .scripts
        .find(script)
        .or_else(|| gpos.scripts.find(ttf_parser::Tag::from_bytes(b"DFLT")))
        .or_else(|| gpos.scripts.find(ttf_parser::Tag::from_bytes(b"latn")))?
        .default_language?;
    let mut indices: Vec<u16> = Vec::new();
    let mut has_kern = false;
    for fi in lang.feature_indices {
        if let Some(f) = gpos.features.get(fi).filter(|f| f.tag == kern) {
            has_kern = true;
            indices.extend(f.lookup_indices);
        }
    }
    if !has_kern {
        return None;
    }
    indices.sort_unstable();
    indices.dedup();
    Some(indices.iter().filter_map(|&i| gpos.lookups.get(i)).collect())
}

/// The first subtable of a pair-adjustment lookup that applies to `left` then `right`,
/// as HarfBuzz picks it: a glyph-pair subtable applies when it lists the pair, a
/// class subtable whenever it covers `left`.
fn gpos_pair_values<'a>(
    lookup: &ttf_parser::opentype_layout::Lookup<'a>,
    left: ttf_parser::GlyphId,
    right: ttf_parser::GlyphId,
) -> Option<(
    ttf_parser::gpos::ValueRecord<'a>,
    ttf_parser::gpos::ValueRecord<'a>,
)> {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    for sub in lookup.subtables.into_iter::<PositioningSubtable>() {
        let PositioningSubtable::Pair(pair) = sub else {
            continue;
        };
        match pair {
            PairAdjustment::Format1 { coverage, sets } => {
                let found = coverage
                    .get(left)
                    .and_then(|i| sets.get(i))
                    .and_then(|set| set.get(right));
                if found.is_some() {
                    return found;
                }
            }
            PairAdjustment::Format2 {
                coverage,
                classes,
                matrix,
            } => {
                if coverage.contains(left) {
                    return matrix.get((classes.0.get(left), classes.1.get(right)));
                }
            }
        }
    }
    None
}

/// A face's kerning, with each script's GPOS lookups found once.
struct Kerning<'a> {
    face: &'a ttf_parser::Face<'a>,
    by_script: Vec<(ttf_parser::Tag, Option<Vec<ttf_parser::opentype_layout::Lookup<'a>>>)>,
}

impl<'a> Kerning<'a> {
    fn new(face: &'a ttf_parser::Face<'a>) -> Self {
        Self {
            face,
            by_script: Vec::new(),
        }
    }

    /// See `kerning_advance`.
    fn pair(
        &mut self,
        script: ttf_parser::Tag,
        left: ttf_parser::GlyphId,
        right: ttf_parser::GlyphId,
    ) -> (f64, f64) {
        let i = match self.by_script.iter().position(|(t, _)| *t == script) {
            Some(i) => i,
            None => {
                self.by_script
                    .push((script, gpos_kern_lookups(self.face, script)));
                self.by_script.len() - 1
            }
        };
        kerning_advance(self.face, self.by_script[i].1.as_deref(), left, right)
    }
}

/// Horizontal kerning between two glyphs, in font units: the change to the left
/// glyph's advance and to the right glyph's advance. The script's GPOS `kern`
/// lookups win; the legacy `kern` table is read only when there are none, as
/// HarfBuzz does. Placement offsets and device (size or variation) deltas are not
/// applied.
fn kerning_advance(
    face: &ttf_parser::Face<'_>,
    gpos_lookups: Option<&[ttf_parser::opentype_layout::Lookup<'_>]>,
    left: ttf_parser::GlyphId,
    right: ttf_parser::GlyphId,
) -> (f64, f64) {
    if let Some(gpos_lookups) = gpos_lookups {
        let mut delta = (0.0, 0.0);
        for lookup in gpos_lookups {
            if let Some((first, second)) = gpos_pair_values(lookup, left, right) {
                delta.0 += f64::from(first.x_advance);
                delta.1 += f64::from(second.x_advance);
            }
        }
        return delta;
    }
    let Some(kern) = face.tables().kern else {
        return (0.0, 0.0);
    };
    let mut delta = 0.0;
    for sub in kern.subtables {
        if sub.horizontal && !sub.variable {
            if let Some(val) = sub.glyphs_kerning(left, right) {
                delta += f64::from(val);
            }
        }
    }
    (delta, 0.0)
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
    // The right glyph's own kerning change to its advance, added after it.
    let mut pending_advance = 0.0_f64;

    for (idx, &ch) in chars.iter().enumerate() {
        let gid_opt = glyph_ids[idx];
        // A pair across a change of script is two runs to HarfBuzz, so is not kerned.
        let same_script = idx > 0 && scripts[idx - 1] == scripts[idx];
        if let (Some(prev), Some(curr), true) = (prev_gid, gid_opt, same_script) {
            let (left, right) = kerning.pair(scripts[idx], prev, curr);
            cursor_x += left;
            pending_advance = right;
        }

        if let Some(gid) = gid_opt {
            if !ch.is_whitespace() {
                let mut collector = GlyphOutlineCollector::new(tol);
                if face.outline_glyph(gid, &mut collector).is_some() {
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
                    let contours: Vec<Vec<(f64, f64)>> = collector
                        .contours
                        .iter()
                        .filter_map(|c| clean_contour(c, eps, min_area))
                        .collect();

                    if !contours.is_empty() {
                        extrude_glyph_contours(
                            &contours,
                            cursor_x,
                            scale,
                            depth,
                            op_id,
                            &mut pieces,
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
        let solid = make_extrude_2d_with_holes(&outer, &holes, 0.0, depth, op_id)?;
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
