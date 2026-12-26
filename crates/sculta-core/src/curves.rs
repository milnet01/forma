//! Curves & 2D Sketch Extrusion with Holes:
//! - Bezier & clamped uniform B-Spline / NURBS 3D curve evaluators (Cox-de Boor)
//! - 2D polygon extrusion with arbitrary inner holes (mutual-visibility bridge + ear-clipping)
//! - Variable-scale & twist 3D rail sweep (`make_sweep_advanced`)

use crate::sorting::SharedSort as _;
use crate::analytic::{AnalyticSurface, SurfaceRef};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::{smallvec, SmallVec};

/// Evaluate a Bezier curve (De Casteljau) across `segs` segments.
pub fn eval_bezier_3d(ctrl: &[Vec3], segs: usize) -> Result<Vec<Vec3>, String> {
    if ctrl.len() < 2 {
        return Err("bezier requires at least 2 control points".into());
    }
    if ctrl.len() > 64 {
        return Err("bezier exceeds 64 control points".into());
    }
    let segs = segs.clamp(4, 128);
    let mut out = Vec::with_capacity(segs + 1);
    let mut work = Vec::with_capacity(ctrl.len());
    for i in 0..=segs {
        let t = (i as f64) / (segs as f64);
        work.clear();
        work.extend_from_slice(ctrl);
        let mut n = work.len();
        while n > 1 {
            for j in 0..(n - 1) {
                work[j] = work[j] * (1.0 - t) + work[j + 1] * t;
            }
            n -= 1;
        }
        out.push(work[0]);
    }
    Ok(out)
}

/// Evaluate a clamped uniform B-Spline / NURBS curve (Cox-de Boor) of `degree` (1..=5).
pub fn eval_nurbs_3d(ctrl: &[Vec3], weights: Option<&[f64]>, degree: usize, segs: usize) -> Result<Vec<Vec3>, String> {
    let n = ctrl.len();
    if n < 2 {
        return Err("nurbs requires at least 2 control points".into());
    }
    if n > 128 {
        return Err("nurbs exceeds 128 control points".into());
    }
    if let Some(given) = weights.map(<[f64]>::len).filter(|&given| given != n) {
        return Err(format!("nurbs needs one weight for each of its {n} control points (got {given})"));
    }
    let p = degree.clamp(1, (n - 1).min(5));
    let segs = segs.clamp(4, 128);

    let mut out = Vec::with_capacity(segs + 1);
    let mut knots = [0.0f64; 136];
    let m = n + p;
    let internal = m - 2 * p;
    for (i, knot) in knots.iter_mut().enumerate().take(m + 1) {
        if i <= p {
            *knot = 0.0;
        } else if i >= m - p {
            *knot = 1.0;
        } else {
            *knot = ((i - p) as f64) / (internal.max(1) as f64);
        }
    }

    let mut basis = [0.0f64; 128];
    let mut next = [0.0f64; 128];
    for s in 0..=segs {
        let u = if s == segs { 1.0 - 1e-12 } else { (s as f64) / (segs as f64) };
        // Cox-de Boor basis evaluation using stack buffers (zero per-sample heap allocs)
        // restricted to the active non-zero knot span `[lo..=span]`.
        let mut span = None;
        for i in 0..n {
            if u >= knots[i] && u < knots[i + 1] {
                basis[i] = 1.0;
                span = Some(i);
            } else {
                basis[i] = 0.0;
            }
        }
        if let Some(sp) = span {
            let mut lo = sp;
            for d in 1..=p {
                let new_lo = sp.saturating_sub(d);
                for i in new_lo..=sp {
                    let d1 = knots[i + d] - knots[i];
                    let t1 = if i >= lo && d1.abs() > 1e-12 {
                        ((u - knots[i]) / d1) * basis[i]
                    } else {
                        0.0
                    };
                    let t2 = if i < sp && i + 1 < n {
                        let d2 = knots[i + d + 1] - knots[i + 1];
                        if d2.abs() > 1e-12 {
                            ((knots[i + d + 1] - u) / d2) * basis[i + 1]
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };
                    next[i] = t1 + t2;
                }
                basis[new_lo..=sp].copy_from_slice(&next[new_lo..=sp]);
                lo = new_lo;
            }
            let mut num = Vec3::ZERO;
            let mut den = 0.0f64;
            for i in lo..=sp {
                let w = weights.and_then(|ws| ws.get(i).copied()).unwrap_or(1.0).max(1e-6);
                let bw = basis[i] * w;
                num += ctrl[i] * bw;
                den += bw;
            }
            out.push(if den.abs() > 1e-12 { num / den } else { ctrl[n - 1] });
        } else {
            out.push(ctrl[n - 1]);
        }
    }
    if let Some(last) = out.last_mut() {
        *last = ctrl[n - 1];
    }
    Ok(out)
}

pub(crate) fn poly_area_2d(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    let mut a = 0.0;
    for i in 0..n {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[(i + 1) % n];
        a += x0 * y1 - x1 * y0;
    }
    0.5 * a
}

pub(crate) fn cross2d(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

pub(crate) fn pt_in_tri_2d(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let c1 = cross2d(a, b, p);
    let c2 = cross2d(b, c, p);
    let c3 = cross2d(c, a, p);
    c1 >= -1e-11 && c2 >= -1e-11 && c3 >= -1e-11
}

pub(crate) fn segs_properly_intersect(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let d1 = cross2d(a, b, c);
    let d2 = cross2d(a, b, d);
    let d3 = cross2d(c, d, a);
    let d4 = cross2d(c, d, b);
    ((d1 > 1e-11 && d2 < -1e-11) || (d1 < -1e-11 && d2 > 1e-11))
        && ((d3 > 1e-11 && d4 < -1e-11) || (d3 < -1e-11 && d4 > 1e-11))
}

/// Triangulates one simple CCW outline (holes already bridged in), returning triples of
/// `indices` entries. Empty when it cannot: see `ear_clip_2d_counted`.
pub fn ear_clip_2d(poly: &[(f64, f64)], indices: &[usize]) -> Vec<[usize; 3]> {
    ear_clip_2d_counted(poly, indices).0
}

/// `ear_clip_2d`, also returning how many corner and point-in-triangle tests it ran.
///
/// As in earcut, the search resumes at the corner after the last ear cut instead of
/// restarting at the first corner, so a thin wall costs O(n^2) rather than O(n^3).
/// When no corner is an ear, it cuts a zero-area corner, else splits the outline
/// along a diagonal that stays inside it; it never cuts an unchecked triangle, which
/// could cover ground outside the outline. Past the work budget, or with no such
/// diagonal, the result is empty, which every caller reads as "could not triangulate".
fn ear_clip_2d_counted(poly: &[(f64, f64)], indices: &[usize]) -> (Vec<[usize; 3]>, u64) {
    let n = poly.len() as u64;
    let mut work = ClipWork { poly, indices, steps: 0, budget: 8 * n * n + 64 };
    let mut tris = Vec::with_capacity(poly.len().saturating_sub(2));
    let mut loops: Vec<Vec<usize>> = vec![(0..poly.len()).collect()];
    while let Some(mut rem) = loops.pop() {
        if !work.clip_ears(&mut rem, &mut tris) {
            return (Vec::new(), work.steps);
        }
        if rem.len() > 3 {
            let Some((i, j)) = work.inside_diagonal(&rem) else {
                return (Vec::new(), work.steps);
            };
            let mut other: Vec<usize> = rem[j..].to_vec();
            other.extend_from_slice(&rem[..=i]);
            rem.truncate(j + 1);
            rem.drain(..i);
            loops.push(other);
            loops.push(rem);
            continue;
        }
        if rem.len() == 3 {
            work.push_tri(&mut tris, rem[0], rem[1], rem[2]);
        }
    }
    (tris, work.steps)
}

/// The polygon, its caller indices and the work counted against the budget, shared by
/// the loops `ear_clip_2d_counted` splits the outline into.
struct ClipWork<'a> {
    poly: &'a [(f64, f64)],
    indices: &'a [usize],
    steps: u64,
    budget: u64,
}

impl ClipWork<'_> {
    fn push_tri(&self, tris: &mut Vec<[usize; 3]>, a: usize, b: usize, c: usize) {
        let (a, b, c) = (self.indices[a], self.indices[b], self.indices[c]);
        if a != b && b != c && c != a {
            tris.push([a, b, c]);
        }
    }

    /// Whether any corner of `rem` other than `ip`, `ic`, `inx` lies in their triangle.
    /// The box test matters for a triangle with no area: `pt_in_tri_2d` alone counts
    /// every point on the line through it, however far along.
    fn has_point_inside(&mut self, rem: &[usize], ip: usize, ic: usize, inx: usize) -> bool {
        let (a, b, c) = (self.poly[ip], self.poly[ic], self.poly[inx]);
        let (lo_x, hi_x) = (a.0.min(b.0).min(c.0) - 1e-9, a.0.max(b.0).max(c.0) + 1e-9);
        let (lo_y, hi_y) = (a.1.min(b.1).min(c.1) - 1e-9, a.1.max(b.1).max(c.1) + 1e-9);
        for &k in rem {
            self.steps += 1;
            if k == ip || k == ic || k == inx {
                continue;
            }
            let pk = self.poly[k];
            // Ignore bridge duplicate coordinates
            if (pk.0 - a.0).abs() < 1e-10 && (pk.1 - a.1).abs() < 1e-10 { continue; }
            if (pk.0 - b.0).abs() < 1e-10 && (pk.1 - b.1).abs() < 1e-10 { continue; }
            if (pk.0 - c.0).abs() < 1e-10 && (pk.1 - c.1).abs() < 1e-10 { continue; }
            if (lo_x..=hi_x).contains(&pk.0) && (lo_y..=hi_y).contains(&pk.1) && pt_in_tri_2d(pk, a, b, c) {
                return true;
            }
        }
        false
    }

    /// Cuts ears from `rem` until three corners remain or none can be cut safely.
    /// A corner is cut if it is an ear, or failing that if its triangle has no area
    /// and holds no other corner. Returns false once the budget is spent.
    fn clip_ears(&mut self, rem: &mut Vec<usize>, tris: &mut Vec<[usize; 3]>) -> bool {
        let mut start = 0usize;
        while rem.len() > 3 {
            let m = rem.len();
            let corner = |rem: &[usize], i: usize| (rem[(i + m - 1) % m], rem[i], rem[(i + 1) % m]);
            let mut cut = None;
            for off in 0..m {
                if self.steps >= self.budget {
                    return false;
                }
                let i = (start + off) % m;
                let (ip, ic, inx) = corner(rem, i);
                self.steps += 1;
                if cross2d(self.poly[ip], self.poly[ic], self.poly[inx]) > 1e-11
                    && !self.has_point_inside(rem, ip, ic, inx)
                {
                    cut = Some(i);
                    break;
                }
            }
            if cut.is_none() {
                for i in 0..m {
                    if self.steps >= self.budget {
                        return false;
                    }
                    let (ip, ic, inx) = corner(rem, i);
                    self.steps += 1;
                    if cross2d(self.poly[ip], self.poly[ic], self.poly[inx]).abs() <= 1e-11
                        && !self.has_point_inside(rem, ip, ic, inx)
                    {
                        cut = Some(i);
                        break;
                    }
                }
            }
            let Some(i) = cut else { return true };
            let (ip, ic, inx) = corner(rem, i);
            self.push_tri(tris, ip, ic, inx);
            rem.remove(i);
            // Both neighbours of the cut corner may have become ears; start at
            // the one before it, so the sweep stays where the outline changed.
            start = (i + rem.len() - 1) % rem.len();
        }
        true
    }

    /// Positions `(i, j)`, `i < j`, of two corners of `rem` joined by a diagonal that
    /// runs inside the outline, crossing and touching no edge (earcut's split).
    fn inside_diagonal(&mut self, rem: &[usize]) -> Option<(usize, usize)> {
        let m = rem.len();
        let p = |i: usize| self.poly[rem[i % m]];
        let ring: Vec<(f64, f64)> = rem.iter().map(|&k| self.poly[k]).collect();
        let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-10 && (a.1 - b.1).abs() < 1e-10;
        for i in 0..m {
            for j in i + 2..m {
                if i == 0 && j == m - 1 {
                    continue;
                }
                self.steps += 1;
                if self.steps >= self.budget {
                    return None;
                }
                let (a, b) = (p(i), p(j));
                if same(a, b)
                    || !locally_inside_2d(p(i + m - 1), a, p(i + 1), b)
                    || !locally_inside_2d(p(j + m - 1), b, p(j + 1), a)
                {
                    continue;
                }
                // Only a pair that passes the corner tests pays for the edge scan.
                self.steps += m as u64;
                let blocked = (0..m).any(|k| {
                    let (e0, e1) = (p(k), p(k + 1));
                    segs_properly_intersect(a, b, e0, e1)
                        || (!same(e0, a) && !same(e0, b) && pt_on_open_seg_2d(e0, a, b))
                });
                let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
                if !blocked && pt_in_poly_2d(mid, &ring) {
                    return Some((i, j));
                }
            }
        }
        None
    }
}

/// Ray-casting point-in-polygon test in 2D (even-odd rule).
pub(crate) fn pt_in_poly_2d(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let n = poly.len();
    let mut inside = false;
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let cond = (yi > p.1) != (yj > p.1);
        if cond {
            let x_int = (xj - xi) * (p.1 - yi) / (yj - yi) + xi;
            if p.0 < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

pub type HoleLoop2d = (Vec<(f64, f64)>, Vec<usize>);

/// Whether `p` lies on the open segment `a`-`b` (not at its ends), within a scale-relative tolerance.
fn pt_on_open_seg_2d(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-24 {
        return false;
    }
    let len = len2.sqrt();
    let tol = 1e-9 * len.max(1.0);
    if cross2d(a, b, p).abs() / len > tol {
        return false;
    }
    let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2;
    let end_eps = tol / len;
    t > end_eps && t < 1.0 - end_eps
}

/// Whether the direction from loop vertex `a` (between `prev` and `next`) toward `b` points into
/// the region on the loop's left (the material side of a CCW outer loop or a CW hole loop).
fn locally_inside_2d(prev: (f64, f64), a: (f64, f64), next: (f64, f64), b: (f64, f64)) -> bool {
    if cross2d(prev, a, next) > 0.0 {
        cross2d(a, next, b) > 0.0 && cross2d(prev, a, b) > 0.0
    } else {
        cross2d(a, next, b) > 0.0 || cross2d(prev, a, b) > 0.0
    }
}

/// Edge tests the exhaustive bridge search may spend in one operation. It runs only when the
/// ray-cast bridge fails its check (degenerate input), and each run costs about N^2 for N
/// stitched points. Callers share one budget across every triangulation an operation makes.
pub(crate) const BRIDGE_SEARCH_BUDGET: u64 = 50_000_000;

/// The step budgets of one extrude2d operation; text3d shares one across a text.
pub(crate) struct ExtrudeBudget {
    /// Bounds the retry at self-crossings (see `make_extrude_2d_with_holes_budgeted`).
    pub(crate) retry_steps: u64,
    /// Bounds the exhaustive hole-bridge search (see `BRIDGE_SEARCH_BUDGET`).
    pub(crate) bridge_steps: u64,
    /// Most holes one outline may have: few for outlines a user writes, more for generated ones.
    pub(crate) max_holes: usize,
}

/// Most holes an outline from a script may have, as many as a list may join.
const MAX_OUTLINE_HOLES: usize = 512;

impl ExtrudeBudget {
    pub(crate) fn new(retry_steps: u64) -> Self {
        Self { retry_steps, bridge_steps: BRIDGE_SEARCH_BUDGET, max_holes: MAX_OUTLINE_HOLES }
    }
}

/// Whether a bridge from hole vertex `h_pts[h_start]` to `stitched[oi]` crosses no edge of the
/// stitched loop or of this hole.
fn bridge_crosses_nothing(stitched: &[(f64, f64)], h_pts: &[(f64, f64)], h_start: usize, oi: usize) -> bool {
    let (hp, op) = (h_pts[h_start], stitched[oi]);
    let (sn, hn) = (stitched.len(), h_pts.len());
    !(0..sn).any(|ei| {
        let en = (ei + 1) % sn;
        ei != oi && en != oi && segs_properly_intersect(hp, op, stitched[ei], stitched[en])
    }) && !(0..hn).any(|ei| {
        let en = (ei + 1) % hn;
        ei != h_start && en != h_start && segs_properly_intersect(hp, op, h_pts[ei], h_pts[en])
    })
}

/// Whether a bridge from hole vertex `h_pts[h_start]` to `stitched[oi]` provably stays inside the
/// region: it crosses no edge, enters each end through its material-side wedge, passes through no
/// vertex of the stitched loop, this hole or any hole still to be stitched, and its midpoint lies
/// inside `outer` and outside every hole (#184: a bridge that ran through its own hole produced
/// overlapping triangles).
fn bridge_is_clear(
    stitched: &[(f64, f64)],
    h_pts: &[(f64, f64)],
    h_start: usize,
    pending: &[&[(f64, f64)]],
    outer: &[(f64, f64)],
    all_holes: &[&[(f64, f64)]],
    oi: usize,
) -> bool {
    if !bridge_crosses_nothing(stitched, h_pts, h_start, oi) {
        return false;
    }
    let (hp, op) = (h_pts[h_start], stitched[oi]);
    let (sn, hn) = (stitched.len(), h_pts.len());
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-10 && (a.1 - b.1).abs() < 1e-10;
    // Enter each end through its material-side wedge: a vertex already used by an
    // earlier bridge appears twice, and only one copy faces this hole.
    let (sp, sn_) = (stitched[(oi + sn - 1) % sn], stitched[(oi + 1) % sn]);
    let (hp_prev, hp_next) = (h_pts[(h_start + hn - 1) % hn], h_pts[(h_start + 1) % hn]);
    if !locally_inside_2d(sp, op, sn_, hp) || !locally_inside_2d(hp_prev, hp, hp_next, op) {
        return false;
    }
    let loops = [stitched, h_pts].into_iter().chain(pending.iter().copied());
    for lp in loops {
        let n = lp.len();
        for i in 0..n {
            let (e0, e1) = (lp[i], lp[(i + 1) % n]);
            if segs_properly_intersect(hp, op, e0, e1)
                || (!same(e0, hp) && !same(e0, op) && pt_on_open_seg_2d(e0, hp, op))
            {
                return false;
            }
        }
    }
    let mid = ((hp.0 + op.0) * 0.5, (hp.1 + op.1) * 0.5);
    pt_in_poly_2d(mid, outer) && !all_holes.iter().any(|h| pt_in_poly_2d(mid, h))
}

/// Earcut's bridge, mirrored to look right from the hole's rightmost vertex: cast a ray in +x to the
/// nearest stitched edge, take that edge's right end, then prefer any stitched vertex inside the
/// triangle between the ray and that end at the smallest angle to the ray. Linear in the stitched
/// loop. `None` when the ray meets no edge (a hole outside the outline).
fn ray_cast_bridge(stitched: &[(f64, f64)], h_pts: &[(f64, f64)], h_start: usize) -> Option<usize> {
    let (hx, hy) = h_pts[h_start];
    let sn = stitched.len();
    let hn = h_pts.len();
    let mut qx = f64::INFINITY;
    let mut m: Option<usize> = None;
    for i in 0..sn {
        let (a, b) = (stitched[i], stitched[(i + 1) % sn]);
        // Only upward edges: the material lies on their left, toward the hole.
        if a.1 <= hy && hy <= b.1 && a.1 < b.1 {
            let x = a.0 + (hy - a.1) * (b.0 - a.0) / (b.1 - a.1);
            if x >= hx && x < qx {
                qx = x;
                m = Some(if a.0 > b.0 { i } else { (i + 1) % sn });
            }
        }
    }
    let mut best = m?;
    let (mx, my) = stitched[best];
    let wedge_ok = |i: usize| {
        let (hp_prev, hp_next) = (h_pts[(h_start + hn - 1) % hn], h_pts[(h_start + 1) % hn]);
        locally_inside_2d(stitched[(i + sn - 1) % sn], stitched[i], stitched[(i + 1) % sn], (hx, hy))
            && locally_inside_2d(hp_prev, (hx, hy), hp_next, stitched[i])
    };
    let mut best_ok = wedge_ok(best);
    let mut tan_min = f64::INFINITY;
    let tri = [(hx, hy), (qx, hy), (mx, my)];
    let in_tri = |p: (f64, f64)| {
        let (d0, d1, d2) = (cross2d(tri[0], tri[1], p), cross2d(tri[1], tri[2], p), cross2d(tri[2], tri[0], p));
        (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
    };
    for (i, &p) in stitched.iter().enumerate() {
        if p.0 <= hx || p.0 > mx || !in_tri(p) || !wedge_ok(i) {
            continue;
        }
        let tan = (hy - p.1).abs() / (p.0 - hx);
        let bx = stitched[best].0;
        if tan < tan_min || (tan == tan_min && (p.0 < bx || !best_ok)) {
            best = i;
            best_ok = true;
            tan_min = tan;
        }
    }
    Some(best)
}

/// Index of the vertex of `stitched` to bridge hole vertex `h_pts[h_start]` (its rightmost) to.
///
/// Takes the ray-cast bridge when `bridge_is_clear` passes it strictly, which costs linear time per
/// hole. Otherwise (degenerate input) it searches every vertex, closest first with ones to the left
/// penalised, strictly and then for plain edge-crossing visibility, while `budget` lasts; past it,
/// it keeps the ray-cast bridge if that crosses no edge. `None` when no bridge qualifies.
fn choose_hole_bridge(
    stitched: &[(f64, f64)],
    h_pts: &[(f64, f64)],
    h_start: usize,
    pending: &[&[(f64, f64)]],
    outer: &[(f64, f64)],
    all_holes: &[&[(f64, f64)]],
    budget: &mut u64,
) -> Option<usize> {
    let ray = ray_cast_bridge(stitched, h_pts, h_start);
    let clear = |oi: usize, strict: bool| {
        if strict {
            bridge_is_clear(stitched, h_pts, h_start, pending, outer, all_holes, oi)
        } else {
            bridge_crosses_nothing(stitched, h_pts, h_start, oi)
        }
    };
    if let Some(oi) = ray {
        if clear(oi, true) {
            return Some(oi);
        }
    }
    let sn = stitched.len() as u64;
    let per_candidate = 2 * (sn + h_pts.len() as u64)
        + pending.iter().map(|p| p.len() as u64).sum::<u64>()
        + all_holes.iter().map(|h| h.len() as u64).sum::<u64>();
    let cost = 2 * sn * per_candidate;
    if cost <= *budget {
        *budget -= cost;
        let hp = h_pts[h_start];
        for strict in [true, false] {
            let mut best: Option<(usize, f64)> = None;
            for (oi, &op) in stitched.iter().enumerate() {
                if !clear(oi, strict) {
                    continue;
                }
                let (dx, dy) = (op.0 - hp.0, op.1 - hp.1);
                let penalty = if dx < -1e-9 { 10.0 } else { 1.0 };
                let score = (dx * dx + dy * dy) * penalty;
                if best.is_none_or(|(_, b)| score < b) {
                    best = Some((oi, score));
                }
            }
            if let Some((oi, _)) = best {
                return Some(oi);
            }
        }
        return None;
    }
    ray.filter(|&oi| clear(oi, false))
}

/// `triangulate_polygon_with_holes_2d` for one face read from a file. Its bridge search is bounded
/// by the face's own size, so the work stays near what `ear_clip_2d` may spend on the same points.
pub fn triangulate_with_holes_2d(
    outer_pts: &[(f64, f64)],
    outer_idx: &[usize],
    holes: &[HoleLoop2d],
) -> Vec<[usize; 3]> {
    let n = outer_pts.len() + holes.iter().map(|(pts, _)| pts.len()).sum::<usize>();
    let mut bridge_steps = (16 * (n as u64).pow(2)).clamp(1_000_000, BRIDGE_SEARCH_BUDGET);
    triangulate_polygon_with_holes_2d(outer_pts, outer_idx, holes, &mut bridge_steps)
}

/// Triangulate a CCW 2D outer polygon with zero or more CW inner holes, returning
/// triangle index triples using the caller's mesh vertex indices. `bridge_steps` bounds the
/// hole-bridge search (`BRIDGE_SEARCH_BUDGET`); empty when a hole finds no bridge or clipping fails.
pub(crate) fn triangulate_polygon_with_holes_2d(
    outer_pts: &[(f64, f64)],
    outer_idx: &[usize],
    holes: &[HoleLoop2d],
    bridge_steps: &mut u64,
) -> Vec<[usize; 3]> {
    if outer_pts.len() < 3 || outer_pts.len() != outer_idx.len() {
        return Vec::new();
    }
    let mut stitched_pts: Vec<(f64, f64)> = outer_pts.to_vec();
    let mut stitched_idx: Vec<usize> = outer_idx.to_vec();

    // Sort holes descending by rightmost X so earlier bridges never obstruct later holes.
    let mut hole_order: Vec<(usize, usize, f64)> = holes
        .iter()
        .enumerate()
        .filter(|(_, (pts, idx))| pts.len() >= 3 && pts.len() == idx.len())
        .filter_map(|(hi, (pts, _))| {
            let (best_j, p) = pts
                .iter()
                .enumerate()
                .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))?;
            // Two holes joined at this corner pass it twice; start from the copy facing the outline.
            let n = pts.len();
            let facing = |j: usize| locally_inside_2d(pts[(j + n - 1) % n], *p, pts[(j + 1) % n], (p.0 + 1.0, p.1));
            let start = (0..n).find(|&j| pts[j] == *p && facing(j)).unwrap_or(best_j);
            Some((hi, start, p.0))
        })
        .collect();
    hole_order.sort_shared_by(|a, b| b.2.total_cmp(&a.2));

    let all_holes: Vec<&[(f64, f64)]> = holes.iter().map(|(p, _)| p.as_slice()).collect();
    let mut pending: Vec<usize> = hole_order.iter().map(|h| h.0).collect();
    for (hi, h_start, _) in hole_order {
        pending.retain(|&p| p != hi);
        let (h_pts, h_idx) = &holes[hi];
        let pend: Vec<&[(f64, f64)]> = pending.iter().map(|&p| holes[p].0.as_slice()).collect();
        let Some(best_oi) = choose_hole_bridge(&stitched_pts, h_pts, h_start, &pend, outer_pts, &all_holes, bridge_steps)
        else {
            return Vec::new();
        };
        let sn = stitched_pts.len();
        let hn = h_pts.len();
        let mut new_pts = Vec::with_capacity(sn + hn + 2);
        let mut new_idx = Vec::with_capacity(sn + hn + 2);
        for i in 0..=best_oi {
            new_pts.push(stitched_pts[i]);
            new_idx.push(stitched_idx[i]);
        }
        for k in 0..=hn {
            let idx = (h_start + k) % hn;
            new_pts.push(h_pts[idx]);
            new_idx.push(h_idx[idx]);
        }
        for i in best_oi..sn {
            new_pts.push(stitched_pts[i]);
            new_idx.push(stitched_idx[i]);
        }
        stitched_pts = new_pts;
        stitched_idx = new_idx;
    }

    ear_clip_2d(&stitched_pts, &stitched_idx)
}

/// How a hole meets the outline or another hole: see `check_extrude2d_holes`.
enum Meet {
    Apart,
    SharedEdge,
    Cross,
    /// A corner of one loop lies partway along an edge of the other.
    Partway(Pt2),
}

pub(crate) fn seg_dist2_2d(p: Pt2, a: Pt2, b: Pt2) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (ex, ey) = (a.0 + t * dx - p.0, a.1 + t * dy - p.1);
    ex * ex + ey * ey
}

fn loops_meet(p: &[Pt2], q: &[Pt2], eps2: f64) -> Meet {
    let near = |u: Pt2, v: Pt2| (u.0 - v.0).powi(2) + (u.1 - v.1).powi(2) <= eps2;
    let mut shared_edge = false;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        for j in 0..q.len() {
            let (c, d) = (q[j], q[(j + 1) % q.len()]);
            if segs_properly_intersect(a, b, c, d) {
                return Meet::Cross;
            }
            // Each edge's first corner, tested against every edge of the other loop.
            for (v, s0, s1) in [(a, c, d), (c, a, b)] {
                if !near(v, s0) && !near(v, s1) && seg_dist2_2d(v, s0, s1) <= eps2 {
                    return Meet::Partway(v);
                }
            }
            shared_edge |= (near(a, c) && near(b, d)) || (near(a, d) && near(b, c));
        }
    }
    if shared_edge { Meet::SharedEdge } else { Meet::Apart }
}

/// The corners and edge midpoints of `p` that are not on `q`'s outline.
pub(crate) fn points_off<'a>(p: &'a [Pt2], q: &'a [Pt2], eps2: f64) -> impl Iterator<Item = Pt2> + 'a {
    let n = p.len();
    let mids = (0..n).map(move |i| ((p[i].0 + p[(i + 1) % n].0) * 0.5, (p[i].1 + p[(i + 1) % n].1) * 0.5));
    let on_q = move |v: &Pt2| (0..q.len()).any(|j| seg_dist2_2d(*v, q[j], q[(j + 1) % q.len()]) <= eps2);
    p.iter().copied().chain(mids).filter(move |v| !on_q(v))
}

/// Non-zero fill, as the extruder uses: a twist's loop inside the outline is solid.
fn inside_nonzero(v: Pt2, q: &[Pt2]) -> bool {
    let mut winding = 0i32;
    for j in 0..q.len() {
        let (a, b) = (q[j], q[(j + 1) % q.len()]);
        if a.1 <= v.1 && b.1 > v.1 && cross2d(a, b, v) > 0.0 {
            winding += 1;
        } else if a.1 > v.1 && b.1 <= v.1 && cross2d(a, b, v) < 0.0 {
            winding -= 1;
        }
    }
    winding != 0
}

/// Above this many edge-pair tests the check is skipped and large outlines keep the
/// triangulation's own errors; at the cap, about 0.2 s in --profile ci.
const HOLE_CHECK_BUDGET: usize = 20_000_000;

/// Checks extrude2d()'s holes before triangulating, naming the hole at fault (#775).
/// Holes may meet the outline or each other only at points that are corners of both,
/// as pixel fonts draw rings, and may share whole edges with the outline. A corner
/// partway along the other loop's edge, a crossing, a hole outside the outline, and
/// holes that overlap, nest or share an edge give walls and caps that pass through
/// each other. text3d skips this, since it builds its own holes; so do inputs too large
/// for `HOLE_CHECK_BUDGET`, and malformed ones, which the extruder refuses itself.
pub fn check_extrude2d_holes(outer: &[Pt2], holes: &[Vec<Pt2>]) -> Result<(), String> {
    let names: Vec<String> = (0..holes.len()).map(|i| i.to_string()).collect();
    check_named_holes(outer, holes, &names)
}

/// `check_extrude2d_holes`, calling `holes[i]` `names[i]` in its messages.
pub(crate) fn check_named_holes(outer: &[Pt2], holes: &[Vec<Pt2>], names: &[String]) -> Result<(), String> {
    if outer.len() < 3 || holes.len() > MAX_OUTLINE_HOLES || holes.iter().any(|h| h.len() < 3) {
        return Ok(());
    }
    let (mut lo, mut hi) = (outer[0], outer[0]);
    for &(x, y) in outer.iter().chain(holes.iter().flatten()) {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let eps = 1e-9 * (hi.0 - lo.0).max(hi.1 - lo.1).max(1.0);
    let eps2 = eps * eps;
    let boxes: Vec<(Pt2, Pt2)> = holes
        .iter()
        .map(|h| {
            h.iter().fold((h[0], h[0]), |(lo, hi), p| ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1))))
        })
        .collect();
    // Holes whose boxes are clear of each other can neither touch nor overlap.
    let clear = |i: usize, j: usize| {
        let ((a_lo, a_hi), (b_lo, b_hi)) = (boxes[i], boxes[j]);
        a_lo.0 > b_hi.0 + eps || b_lo.0 > a_hi.0 + eps || a_lo.1 > b_hi.1 + eps || b_lo.1 > a_hi.1 + eps
    };
    let work = (0..holes.len()).fold(0usize, |sum, i| {
        let near: usize = (0..i).filter(|&j| !clear(i, j)).map(|j| 2 * holes[j].len()).sum();
        sum.saturating_add(holes[i].len().saturating_mul(outer.len() + near))
    });
    if work > HOLE_CHECK_BUDGET {
        return Ok(());
    }
    let not_inside = |i: usize| format!("extrude2d hole {} is not inside the outline (it crosses it or lies outside)", names[i]);
    for (i, h) in holes.iter().enumerate() {
        match loops_meet(h, outer, eps2) {
            Meet::Cross => return Err(not_inside(i)),
            Meet::Partway((x, y)) => {
                let i = &names[i];
                return Err(format!(
                    "extrude2d hole {i} touches the outline at ({x}, {y}), which is not a corner of both; \
                     add that corner to the other one or move the hole off the outline"
                ))
            }
            Meet::Apart | Meet::SharedEdge => {}
        }
        // Every point, not one: a hole can leave through one shared corner and return
        // through another. A hole that is the whole outline gets the extruder's "no area".
        if points_off(h, outer, eps2).any(|v| !inside_nonzero(v, outer)) {
            return Err(not_inside(i));
        }
        for (j, g) in holes[..i].iter().enumerate().filter(|&(j, _)| !clear(i, j)) {
            let (j, i) = (&names[j], &names[i]);
            let overlap =
                || format!("extrude2d holes {j} and {i} overlap, or one lies inside the other; merge them into one hole");
            match loops_meet(h, g, eps2) {
                Meet::Cross | Meet::SharedEdge => return Err(overlap()),
                Meet::Partway((x, y)) => {
                    return Err(format!(
                        "extrude2d holes {j} and {i} overlap or touch at ({x}, {y}), which is not a corner of both; \
                         merge them into one hole or move them apart"
                    ))
                }
                Meet::Apart => {}
            }
            if points_off(h, g, eps2).any(|v| inside_nonzero(v, g)) || points_off(g, h, eps2).any(|v| inside_nonzero(v, h)) {
                return Err(overlap());
            }
        }
    }
    Ok(())
}

/// Extrude a 2D polygon with arbitrary inner holes along Z in `[z0, z1]` into a 100% watertight solid!
/// Uses mutual-visibility hole bridging (sorted by rightmost hole vertex) + ear-clipping triangulation.
pub fn make_extrude_2d_with_holes(
    outer_in: &[(f64, f64)],
    holes_in: &[Vec<(f64, f64)>],
    z0: f64,
    z1: f64,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let mut budget = ExtrudeBudget::new(u64::MAX);
    make_extrude_2d_with_holes_budgeted(outer_in, holes_in, z0, z1, op_id, &mut budget)
}

/// `make_extrude_2d_with_holes`, with `budget.retry_steps` bounding the retry at self-crossings:
/// each retry is charged the steps it spends, and once none are left a retry fails as
/// too complex without starting. The last one may overrun by its own work: for a
/// text3d glyph (2048 points at most, 4096 once cut) about ten times the budget.
/// Hole bridging is charged to `budget.bridge_steps` instead. text3d shares one budget across a text.
pub(crate) fn make_extrude_2d_with_holes_budgeted(
    outer_in: &[(f64, f64)],
    holes_in: &[Vec<(f64, f64)>],
    z0: f64,
    z1: f64,
    op_id: u32,
    budget: &mut ExtrudeBudget,
) -> Result<PolyMesh, String> {
    if outer_in.len() < 3 {
        return Err("extrude2d requires at least 3 outer polygon points".into());
    }
    if holes_in.len() > budget.max_holes {
        return Err(format!("extrude2d exceeds maximum of {} holes", budget.max_holes));
    }
    let (z_lo, z_hi) = if z0 <= z1 { (z0, z1) } else { (z1, z0) };
    if (z_hi - z_lo).abs() < 1e-6 {
        return Err("extrude2d height must be non-zero".into());
    }

    let mut outer = outer_in.to_vec();
    if poly_area_2d(&outer) < 0.0 {
        outer.reverse(); // CCW
    }

    let mut holes: Vec<Vec<(f64, f64)>> = Vec::with_capacity(holes_in.len());
    for h in holes_in {
        if h.len() < 3 {
            return Err("each hole polygon must have >= 3 points".into());
        }
        let mut hv = h.clone();
        if poly_area_2d(&hv) > 0.0 {
            hv.reverse(); // CW for inner holes
        }
        holes.push(hv);
    }

    // An outline that crosses itself cannot be ear clipped; only then is it cut at its
    // crossings, so outlines that clip as they are keep their old result.
    let ExtrudeBudget { retry_steps, bridge_steps, .. } = budget;
    match extrude_pieces(outer.clone(), holes.clone(), None, bridge_steps, z_lo, z_hi, op_id) {
        Err(e) if e == TOO_COMPLEX => {
            extrude_pieces(outer, holes, Some(retry_steps), bridge_steps, z_lo, z_hi, op_id).map_err(|_| e)
        }
        result => result,
    }
}

/// Extrudes each piece `split_at_touch_points` gives as its own shell, in one mesh.
fn extrude_pieces(
    outer: Vec<Pt2>,
    holes: Vec<Vec<Pt2>>,
    at_crossings: Option<&mut u64>,
    bridge_steps: &mut u64,
    z_lo: f64,
    z_hi: f64,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let mut out: Option<PolyMesh> = None;
    // A hole that cancels the outline, wholly or in part, can leave pieces with no area.
    let mut at_crossings = at_crossings;
    let pieces = split_at_touch_points(outer, holes, at_crossings.as_deref_mut())
        .ok_or(TOO_COMPLEX)?
        .into_iter()
        .filter(|(piece, _)| piece.len() >= 3 && poly_area_2d(piece) > 0.0);
    for (piece, piece_holes) in pieces {
        let mut clip_steps = 0;
        let solid = extrude_oriented(&piece, &piece_holes, z_lo, z_hi, op_id, &mut clip_steps, bridge_steps);
        if let Some(retry_steps) = at_crossings.as_deref_mut() {
            *retry_steps = retry_steps.saturating_sub(clip_steps);
        }
        let solid = solid?;
        match &mut out {
            Some(m) => m.append_mesh(&solid),
            None => out = Some(solid),
        }
    }
    out.ok_or_else(|| "extrude2d: the holes leave the outline no area".into())
}

type Pt2 = (f64, f64);
/// An outline with its holes.
type Piece = (Vec<Pt2>, Vec<Vec<Pt2>>);

/// The error extrude2d gives when ear clipping fails; the retry at crossings keys on it.
const TOO_COMPLEX: &str = "extrude2d: outline is too complex to triangulate";

/// Cuts a counter-clockwise outline with clockwise holes into pieces that meet only at
/// points, each to be extruded as its own closed shell. Pixel fonts draw a ring whose
/// hole meets it at corners ('©' in clacon.ttf) and outlines that touch themselves;
/// as one shell those need edges shared by four faces, and ear clipping across such a
/// point can cut a hole's corner as if it were solid. A hole sharing a vertex with the
/// outline is spliced in there, then the outline is cut where it passes one point twice
/// and both sides enclose area. An outline that touches nothing comes back whole.
/// With `at_crossings` (the retry's step budget, charged what the cutting spends), it
/// is first cut where it crosses itself too; pieces may then overlap, so two are kept
/// apart only if neither lies inside the other. `None` when the budget is spent.
fn split_at_touch_points(
    outer: Vec<Pt2>,
    mut holes: Vec<Vec<Pt2>>,
    at_crossings: Option<&mut u64>,
) -> Option<Vec<Piece>> {
    let key = |p: Pt2| ((p.0 + 0.0).to_bits(), (p.1 + 0.0).to_bits());
    let mut ring = outer;
    loop {
        let mut at: std::collections::HashMap<(u64, u64), Vec<usize>> = std::collections::HashMap::new();
        for (i, &p) in ring.iter().enumerate() {
            at.entry(key(p)).or_default().push(i);
        }
        // Where the outline passes the shared point more than once (it touches itself
        // there, or an earlier hole was spliced in there), enter through the copy whose
        // solid wedge holds the hole.
        let rn = ring.len();
        let found = holes.iter().enumerate().find_map(|(hi, h)| {
            h.iter().enumerate().find_map(|(q, &hp)| {
                let copies = at.get(&key(hp))?;
                let toward = h[(q + 1) % h.len()];
                let facing = copies.iter().copied().find(|&p| {
                    locally_inside_2d(ring[(p + rn - 1) % rn], ring[p], ring[(p + 1) % rn], toward)
                });
                Some((hi, facing.unwrap_or(copies[0]), q))
            })
        });
        let Some((hi, p, q)) = found else { break };
        let h = holes.swap_remove(hi);
        let hn = h.len();
        // Enter the hole where it meets the outline, go once round it, and leave there.
        let mut spliced = Vec::with_capacity(ring.len() + hn);
        spliced.extend_from_slice(&ring[..=p]);
        spliced.extend((1..=hn).map(|k| h[(q + k) % hn]));
        spliced.extend_from_slice(&ring[p + 1..]);
        ring = drop_spikes(spliced);
    }
    let mut retry = at_crossings;
    let ring = match retry.as_deref_mut() {
        Some(0) => return None,
        Some(retry_steps) => {
            // The pairwise crossing test.
            let n = ring.len() as u64;
            *retry_steps = retry_steps.saturating_sub(n * n.saturating_sub(1) / 2);
            let cut = insert_crossings(ring);
            // No crossing added and no point passed twice: nothing below would cut,
            // so the retry would repeat the first pass and fail the same way.
            let mut keys = std::collections::HashSet::new();
            if cut.len() as u64 == n && cut.iter().all(|&p| keys.insert(key(p))) {
                return None;
            }
            cut
        }
        None => ring,
    };
    let at_crossings = retry.is_some();
    let mut spent = 0u64;

    // Each split costs a pass over the loop per repeated point, so a crafted outline is
    // bounded like ear clipping: past the budget the rest stays whole.
    let n = ring.len() as u64;
    let mut budget = 8 * n * n + 64;
    let mut pieces = Vec::new();
    let mut todo = vec![ring];
    'loops: while let Some(r) = todo.pop() {
        let mut seen: std::collections::HashMap<(u64, u64), Vec<usize>> = std::collections::HashMap::new();
        for j in 0..r.len() {
            let earlier = seen.entry(key(r[j])).or_default();
            for &i in earlier.iter() {
                if budget < r.len() as u64 {
                    break;
                }
                budget -= r.len() as u64;
                spent += r.len() as u64;
                let mut inner = r[i..j].to_vec();
                let mut rest: Vec<Pt2> = r[j..].iter().chain(&r[..i]).copied().collect();
                let (a_inner, a_rest) = (poly_area_2d(&inner), poly_area_2d(&rest));
                // A loop wound backwards is still filled under non-zero fill where no
                // other part of the outline covers it (a self-crossing 'G' in clacon.ttf).
                let backwards = if a_inner < 0.0 && a_rest > 0.0 {
                    Some((&mut inner, &rest))
                } else if a_rest < 0.0 && a_inner > 0.0 {
                    Some((&mut rest, &inner))
                } else {
                    None
                };
                let mut outside = |piece: &[Pt2], other: &[Pt2]| {
                    let (inside, steps) = interior_point(piece);
                    budget = budget.saturating_sub(steps);
                    spent += steps;
                    inside.is_some_and(|p| !pt_in_poly_2d(p, other))
                };
                let split = match backwards {
                    Some((lobe, other)) if at_crossings => {
                        lobe.reverse();
                        outside(lobe, other)
                    }
                    Some(_) => false,
                    None if a_inner > 0.0 && a_rest > 0.0 && at_crossings => {
                        outside(&inner, &rest) && outside(&rest, &inner)
                    }
                    None => a_inner > 0.0 && a_rest > 0.0,
                };
                if split {
                    todo.push(inner);
                    todo.push(rest);
                    continue 'loops;
                }
            }
            earlier.push(j);
        }
        pieces.push(r);
    }
    if let Some(retry_steps) = retry {
        *retry_steps = retry_steps.saturating_sub(spent);
    }

    // A hole goes with the piece around it; one inside none stays with the first, as
    // an unsplit outline would take it.
    let mut out: Vec<Piece> = pieces.into_iter().map(|p| (p, Vec::new())).collect();
    for h in holes {
        let k = out.iter().position(|(p, _)| pt_in_poly_2d(h[0], p)).unwrap_or(0);
        out[k].1.push(h);
    }
    Some(out)
}

/// `ring` with each point where two of its edges cross added to both edges, so the
/// outline passes it twice and `split_at_touch_points` can cut there. Skipped where the
/// cut outline would pass 4096 points: an outline crossing itself thousands of times
/// takes seconds to split and clip, each time it is extruded. Ear clipping then fails.
fn insert_crossings(ring: Vec<Pt2>) -> Vec<Pt2> {
    const MAX_POINTS: usize = 4096;
    let n = ring.len();
    if !(4..=MAX_POINTS).contains(&n) {
        return ring;
    }
    // Each crossing adds one point to each of its two edges.
    let mut points = n;
    let mut cuts: Vec<Vec<(f64, Pt2)>> = vec![Vec::new(); n];
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (c, d) = (ring[j], ring[(j + 1) % n]);
            if segs_properly_intersect(a, b, c, d) {
                let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
                let den = r.0 * s.1 - r.1 * s.0;
                let (qx, qy) = (c.0 - a.0, c.1 - a.1);
                let t = (qx * s.1 - qy * s.0) / den;
                let u = (qx * r.1 - qy * r.0) / den;
                // One computed point for both edges, so the two passes match exactly.
                let p = (a.0 + t * r.0, a.1 + t * r.1);
                points += 2;
                if points > MAX_POINTS {
                    return ring;
                }
                cuts[i].push((t, p));
                cuts[j].push((u, p));
            }
        }
    }
    if cuts.iter().all(Vec::is_empty) {
        return ring;
    }
    let mut out = Vec::with_capacity(n);
    for (p, mut c) in ring.into_iter().zip(cuts) {
        out.push(p);
        c.sort_shared_by(|x, y| x.0.total_cmp(&y.0));
        out.extend(c.into_iter().map(|(_, q)| q));
    }
    out
}

/// A point inside the counter-clockwise loop `lobe` (the centre of one of its
/// triangles), with the work spent finding it.
fn interior_point(lobe: &[Pt2]) -> (Option<Pt2>, u64) {
    let idx: Vec<usize> = (0..lobe.len()).collect();
    let (tris, steps) = ear_clip_2d_counted(lobe, &idx);
    let centre = tris.first().map(|t| {
        let (a, b, c) = (lobe[t[0]], lobe[t[1]], lobe[t[2]]);
        ((a.0 + b.0 + c.0) / 3.0, (a.1 + b.1 + c.1) / 3.0)
    });
    (centre, steps)
}

/// `ring` without its zero-width spikes: a run out and straight back along the same
/// points (`x, y, x` becomes `x`). A hole spliced in where it shares edges with the
/// outline leaves one along each shared stretch, and removing them cuts the hole out.
fn drop_spikes(ring: Vec<Pt2>) -> Vec<Pt2> {
    let mut out: Vec<Pt2> = Vec::with_capacity(ring.len());
    for p in ring {
        if out.last() == Some(&p) {
            continue;
        }
        if out.len() >= 2 && out[out.len() - 2] == p {
            out.pop();
            continue;
        }
        out.push(p);
    }
    // The same across the seam between the last point and the first.
    loop {
        let n = out.len();
        if (n >= 2 && out[n - 1] == out[0]) || (n >= 3 && out[n - 2] == out[0]) {
            out.pop();
        } else if n >= 3 && out[n - 1] == out[1] {
            out.remove(0);
        } else {
            break;
        }
    }
    out
}

/// `make_extrude_2d_with_holes` for one piece: `outer` counter-clockwise, `holes` clockwise.
fn extrude_oriented(
    outer: &[Pt2],
    holes: &[Vec<Pt2>],
    z_lo: f64,
    z_hi: f64,
    op_id: u32,
    clip_steps: &mut u64,
    bridge_steps: &mut u64,
) -> Result<PolyMesh, String> {
    // Add all bottom and top vertices directly to PolyMesh
    let mut m = PolyMesh::new();
    let mut bot_loops: Vec<Vec<usize>> = Vec::with_capacity(1 + holes.len());
    let mut top_loops: Vec<Vec<usize>> = Vec::with_capacity(1 + holes.len());

    let mut add_loop = |pts: &[(f64, f64)]| -> (Vec<usize>, Vec<usize>) {
        let mut bl = Vec::with_capacity(pts.len());
        let mut tl = Vec::with_capacity(pts.len());
        for &(x, y) in pts {
            bl.push(m.add_vert(Vec3::new(x, y, z_lo)));
            tl.push(m.add_vert(Vec3::new(x, y, z_hi)));
        }
        (bl, tl)
    };
    let (ob, ot) = add_loop(outer);
    bot_loops.push(ob);
    top_loops.push(ot);
    for h in holes {
        let (hb, ht) = add_loop(h);
        bot_loops.push(hb);
        top_loops.push(ht);
    }

    // Build side walls: outer (CCW -> outward) and inner holes (CW -> inward toward hole cavity!)
    for (li, (bl, tl)) in bot_loops.iter().zip(top_loops.iter()).enumerate() {
        let k = bl.len();
        let tag = if li == 0 { "side" } else { "hole" };
        for i in 0..k {
            let ni = (i + 1) % k;
            m.add_face(smallvec![bl[i], bl[ni], tl[ni], tl[i]], op_id, Some(tag));
        }
    }

    // Bridge all holes into the outer polygon (sorted descending by max-X vertex of each hole)
    let mut hole_order: Vec<(usize, usize, f64)> = holes
        .iter()
        .enumerate()
        .filter_map(|(hi, h)| {
            let (best_j, p) = h
                .iter()
                .enumerate()
                .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))?;
            Some((hi, best_j, p.0))
        })
        .collect();
    hole_order.sort_shared_by(|a, b| b.2.total_cmp(&a.2));

    let mut stitched_pts: Vec<(f64, f64)> = outer.to_vec();
    let mut stitched_top: Vec<usize> = top_loops[0].clone();
    let mut stitched_bot: Vec<usize> = bot_loops[0].clone();

    let all_holes: Vec<&[(f64, f64)]> = holes.iter().map(Vec::as_slice).collect();
    let mut pending: Vec<usize> = hole_order.iter().map(|h| h.0).collect();
    for (hi, h_start, _) in hole_order {
        pending.retain(|&p| p != hi);
        let h_pts = &holes[hi];
        let h_top = &top_loops[hi + 1];
        let h_bot = &bot_loops[hi + 1];
        let pend: Vec<&[(f64, f64)]> = pending.iter().map(|&p| holes[p].as_slice()).collect();
        let best_oi = choose_hole_bridge(&stitched_pts, h_pts, h_start, &pend, outer, &all_holes, bridge_steps)
            .ok_or(TOO_COMPLEX)?;
        let sn = stitched_pts.len();

        // Splice hole loop (starting at h_start) into stitched polygon at best_oi
        let hn = h_pts.len();
        let mut new_pts = Vec::with_capacity(sn + hn + 2);
        let mut new_top = Vec::with_capacity(sn + hn + 2);
        let mut new_bot = Vec::with_capacity(sn + hn + 2);

        for i in 0..=best_oi {
            new_pts.push(stitched_pts[i]);
            new_top.push(stitched_top[i]);
            new_bot.push(stitched_bot[i]);
        }
        for k in 0..=hn {
            let idx = (h_start + k) % hn;
            new_pts.push(h_pts[idx]);
            new_top.push(h_top[idx]);
            new_bot.push(h_bot[idx]);
        }
        for i in best_oi..sn {
            new_pts.push(stitched_pts[i]);
            new_top.push(stitched_top[i]);
            new_bot.push(stitched_bot[i]);
        }
        stitched_pts = new_pts;
        stitched_top = new_top;
        stitched_bot = new_bot;
    }

    // Triangulate top cap (CCW -> +Z) and bottom cap (CW -> -Z)
    // Ear clipping work is added to `clip_steps`; the bottom cap is not tried once the
    // top cap has failed.
    let (top_tris, steps) = ear_clip_2d_counted(&stitched_pts, &stitched_top);
    *clip_steps += steps;
    if top_tris.is_empty() {
        return Err(TOO_COMPLEX.into());
    }
    let (bot_tris, steps) = ear_clip_2d_counted(&stitched_pts, &stitched_bot);
    *clip_steps += steps;
    if bot_tris.is_empty() {
        return Err(TOO_COMPLEX.into());
    }
    let s_top = m.add_surface(AnalyticSurface::plane(Vec3::new(0.0, 0.0, z_hi), Vec3::Z));
    let s_bot = m.add_surface(AnalyticSurface::plane(Vec3::new(0.0, 0.0, z_lo), -Vec3::Z));
    let side_count = m.faces.len();
    for [a, b, c] in top_tris {
        let fi = m.add_face(smallvec![a, b, c], op_id, Some("top"));
        m.faces[fi].surface = Some(SurfaceRef::new(s_top, true));
    }
    for [a, b, c] in bot_tris {
        let fi = m.add_face(smallvec![a, c, b], op_id, Some("bottom"));
        m.faces[fi].surface = Some(SurfaceRef::new(s_bot, true));
    }
    m.ensure_outward_winding();
    let mut face_cursor = 0usize;
    tag_extrude_2d_loop_surfaces(&mut m, outer, face_cursor, z_lo, z_hi);
    face_cursor += outer.len();
    for h in holes {
        tag_extrude_2d_loop_surfaces(&mut m, h, face_cursor, z_lo, z_hi);
        face_cursor += h.len();
    }
    debug_assert_eq!(face_cursor, side_count);
    Ok(m)
}

/// Circumcircle `(cx, cy, r)` of three 2D points, or `None` if nearly collinear.
fn circumcircle_2d(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<(f64, f64, f64)> {
    let ax = b.0 - a.0;
    let ay = b.1 - a.1;
    let bx = c.0 - a.0;
    let by = c.1 - a.1;
    let d = 2.0 * (ax * by - ay * bx);
    if d.abs() <= 1e-12 {
        return None;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let ux = (by * a2 - ay * b2) / d;
    let uy = (ax * b2 - bx * a2) / d;
    let r = ux.hypot(uy);
    if !r.is_finite() || r <= 1e-6 {
        return None;
    }
    Some((a.0 + ux, a.1 + uy, r))
}

/// Recognize full circles and circular arc runs (`>= 3` consecutive edges) on an extruded 2D loop
/// and tag their side quads with exact [`AnalyticSurface::Cylinder`] records, tagging remaining
/// straight walls as [`AnalyticSurface::Plane`] (#879).
pub(crate) fn tag_extrude_2d_loop_surfaces(
    m: &mut PolyMesh,
    pts: &[(f64, f64)],
    face_start: usize,
    z_lo: f64,
    z_hi: f64,
) {
    let k = pts.len();
    if k < 3 || face_start + k > m.faces.len() {
        return;
    }
    let z_mid = 0.5 * (z_lo + z_hi);
    let mut tagged = vec![false; k];

    let edge_dir = |i: usize| -> (f64, f64, f64) {
        let a = pts[i];
        let b = pts[(i + 1) % k];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let l = dx.hypot(dy);
        if l > 1e-12 {
            (dx / l, dy / l, l)
        } else {
            (0.0, 0.0, 0.0)
        }
    };
    let turn_angle = |v: usize| -> f64 {
        let (x0, y0, l0) = edge_dir((v + k - 1) % k);
        let (x1, y1, l1) = edge_dir(v);
        if l0 <= 1e-12 || l1 <= 1e-12 {
            return 0.0;
        }
        (x0 * y1 - y0 * x1).atan2(x0 * x1 + y0 * y1)
    };

    let min_ang = 0.5_f64.to_radians();
    let max_ang = 30.0_f64.to_radians();

    // Fast path: full closed circular loop. Corners on one circle are not enough: a half disc or an
    // octagon has them too, so every turn must also be small and the sides about equal.
    if k >= 12 {
        if let Some((cx, cy, r)) = circumcircle_2d(pts[0], pts[k / 3], pts[(2 * k) / 3]) {
            let tol = 1e-5 * r.max(1.0);
            let all_on = pts
                .iter()
                .all(|&(x, y)| ((x - cx).hypot(y - cy) - r).abs() <= tol);
            let turns_like_an_arc = (0..k).all(|v| {
                let ang = turn_angle(v).abs();
                ang > 1e-9 && ang <= max_ang + 1e-9
            });
            let (shortest, longest) = (0..k)
                .map(|i| edge_dir(i).2)
                .fold((f64::INFINITY, 0.0_f64), |(lo, hi), l| (lo.min(l), hi.max(l)));
            if all_on && turns_like_an_arc && longest <= 1.25 * shortest {
                let area = poly_area_2d(pts);
                let same_sense = area > 0.0;
                let sid = m.add_surface(AnalyticSurface::cylinder(
                    Vec3::new(cx, cy, z_mid),
                    Vec3::Z,
                    r,
                ));
                let sr = SurfaceRef::new(sid, same_sense);
                for f in m.faces.iter_mut().skip(face_start).take(k) {
                    f.surface = Some(sr);
                }
                return;
            }
        }
    }

    // General path: detect maximal circular arc runs of >= 3 consecutive chords (e.g. rect2d(r=),
    // fillet2d, slot2d, or cut2d(circle2d) notches).
    for seed in 0..k {
        if tagged[seed] {
            continue;
        }
        let v_mid = (seed + 1) % k;
        let ang = turn_angle(v_mid);
        if ang.abs() < min_ang || ang.abs() > max_ang {
            continue;
        }
        let (_, _, len_a) = edge_dir(seed);
        let (_, _, len_b) = edge_dir(v_mid);
        if len_a <= 1e-12 || len_b <= 1e-12 {
            continue;
        }
        let ratio = len_a.max(len_b) / len_a.min(len_b);
        if ratio > 1.25 {
            continue;
        }
        let p_prev = pts[seed];
        let p_cur = pts[v_mid];
        let p_next = pts[(v_mid + 1) % k];
        let Some((cx, cy, r)) = circumcircle_2d(p_prev, p_cur, p_next) else {
            continue;
        };
        let tol = 1e-5 * r.max(1.0);
        let turn_sign = ang.signum();
        let ref_len = 0.5 * (len_a + len_b);
        let ref_ang = ang.abs();
        let on_circle = |vi: usize| -> bool {
            let (x, y) = pts[vi];
            ((x - cx).hypot(y - cy) - r).abs() <= tol
        };
        let chord_ok = |clen: f64| -> bool {
            clen >= 0.75 * ref_len && clen <= 1.25 * ref_len
        };
        let turn_ok = |ta: f64| -> bool {
            ta * turn_sign > 0.0 && ta.abs() >= 0.75 * ref_ang && ta.abs() <= 1.25 * ref_ang
        };

        // Extend edge run backward and forward from `seed` while vertices stay on `(cx, cy, r)`,
        // chord lengths stay uniform, and consecutive chords turn consistently in `turn_sign`.
        let mut run: Vec<usize> = vec![seed];
        let mut cur_e = (seed + 1) % k;
        while run.len() < k && !tagged[cur_e] {
            let v_start = cur_e;
            let v_end = (cur_e + 1) % k;
            let (_, _, clen) = edge_dir(cur_e);
            if !on_circle(v_end) || !chord_ok(clen) || !turn_ok(turn_angle(v_start)) {
                break;
            }
            run.push(cur_e);
            cur_e = (cur_e + 1) % k;
        }
        let mut prev_e = (seed + k - 1) % k;
        while run.len() < k && !tagged[prev_e] && !run.contains(&prev_e) {
            let v_start = prev_e;
            let v_end = (prev_e + 1) % k;
            let (_, _, clen) = edge_dir(prev_e);
            if !on_circle(v_start) || !chord_ok(clen) || !turn_ok(turn_angle(v_end)) {
                break;
            }
            run.insert(0, prev_e);
            prev_e = (prev_e + k - 1) % k;
        }

        if run.len() >= 3 {
            let same_sense = turn_sign > 0.0;
            let sid = m.add_surface(AnalyticSurface::cylinder(
                Vec3::new(cx, cy, z_mid),
                Vec3::Z,
                r,
            ));
            let sr = SurfaceRef::new(sid, same_sense);
            for ei in run {
                tagged[ei] = true;
                m.faces[face_start + ei].surface = Some(sr);
            }
        }
    }

    for (ei, &is_tagged) in tagged.iter().enumerate() {
        if is_tagged {
            continue;
        }
        let fi = face_start + ei;
        let n = m.face_normal(fi);
        if n.len_sq() > 0.5 {
            let p0 = m.verts[m.faces[fi].verts[0]];
            let sid = m.add_surface(AnalyticSurface::plane(p0, n));
            m.faces[fi].surface = Some(SurfaceRef::new(sid, true));
        }
    }
}

/// End-cap style for open [`make_sweep_advanced_ex`] and [`make_tube_tapered`] solids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SweepCap {
    /// Planar start and end caps (or a single watertight apex when an endpoint scale is `0`).
    #[default]
    Flat,
    /// Smooth hemispherical dome caps on both open ends (when endpoint scale > 0).
    Round,
    /// Planar start cap and smooth dome end cap (when end scale > 0).
    RoundTip,
}

/// Evaluate Fritsch-Carlson monotone piecewise cubic Hermite (PCHIP) scale factors across
/// `n_rings` path stations without negative overshoot.
pub fn eval_pchip_scales(
    scales: &[f64],
    n_rings: usize,
    closed: bool,
    what: &str,
) -> Result<Vec<f64>, String> {
    if scales.is_empty() {
        return Err(format!("{what}: scales list must not be empty"));
    }
    if scales.len() > 256 {
        return Err(format!("{what}: scales list exceeds 256 entries"));
    }
    if scales.iter().any(|s| !s.is_finite() || *s < 0.0) {
        return Err(format!(
            "{what}: scales must be finite non-negative numbers"
        ));
    }
    let out: Vec<f64> = if scales.len() == n_rings {
        scales.to_vec()
    } else if scales.len() == 1 {
        vec![scales[0]; n_rings]
    } else if scales.len() == 2 {
        (0..n_rings)
            .map(|i| {
                let u = (i as f64) / ((n_rings - 1).max(1) as f64);
                (scales[0] + (scales[1] - scales[0]) * u).max(0.0)
            })
            .collect()
    } else {
        let m = scales.len();
        let h = 1.0 / ((m - 1) as f64);
        let d: Vec<f64> = (0..(m - 1)).map(|k| (scales[k + 1] - scales[k]) / h).collect();
        let mut tang = vec![0.0f64; m];
        for k in 1..(m - 1) {
            if d[k - 1] * d[k] > 0.0 {
                tang[k] = 2.0 / (1.0 / d[k - 1] + 1.0 / d[k]);
            }
        }
        // Shape-preserving Fritsch-Carlson one-sided endpoint tangents.
        let end_tangent = |d0: f64, d1: f64| -> f64 {
            let mut t = 1.5 * d0 - 0.5 * d1;
            if t * d0 <= 0.0 {
                t = 0.0;
            } else if d0 * d1 <= 0.0 && t.abs() > 3.0 * d0.abs() {
                t = 3.0 * d0;
            }
            t
        };
        tang[0] = end_tangent(d[0], d[1]);
        tang[m - 1] = end_tangent(d[m - 2], d[m - 3]);
        (0..n_rings)
            .map(|i| {
                let u = (i as f64) / ((n_rings - 1).max(1) as f64);
                let seg = ((u / h).floor() as usize).min(m - 2);
                let s = ((u - (seg as f64) * h) / h).clamp(0.0, 1.0);
                let s2 = s * s;
                let s3 = s2 * s;
                let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
                let h10 = s3 - 2.0 * s2 + s;
                let h01 = -2.0 * s3 + 3.0 * s2;
                let h11 = s3 - s2;
                (h00 * scales[seg] + h10 * h * tang[seg] + h01 * scales[seg + 1] + h11 * h * tang[seg + 1])
                    .max(0.0)
            })
            .collect()
    };

    if closed {
        if out.iter().any(|&s| s <= 1e-6) {
            return Err(format!(
                "{what}: closed loop requires all profile scales > 0"
            ));
        }
    } else {
        if out.iter().all(|&s| s <= 1e-6) {
            return Err(format!("{what}: at least one profile scale must be > 0"));
        }
        if n_rings > 2 && out[1..(n_rings - 1)].iter().any(|&s| s <= 1e-6) {
            return Err(format!(
                "{what}: interior profile scales must be > 0 (only open endpoints may taper to 0)"
            ));
        }
    }
    Ok(out)
}

/// Add a watertight hemispherical dome cap onto an open sweep/tube ring.
fn add_round_cap(
    m: &mut PolyMesh,
    ring: &[usize],
    center: Vec3,
    outward_dir: Vec3,
    is_start: bool,
    op_id: u32,
    tag: &'static str,
) {
    let np = ring.len();
    if np < 3 {
        return;
    }
    let offsets: Vec<Vec3> = ring.iter().map(|&vi| m.verts[vi] - center).collect();
    let cap_r = offsets.iter().map(|v| v.len()).sum::<f64>() / (np as f64);
    if !cap_r.is_finite() || cap_r <= 1e-9 {
        return;
    }
    const DOME_STEPS: usize = 4;
    let mut prev: Vec<usize> = ring.to_vec();
    for step in 1..DOME_STEPS {
        let phi = std::f64::consts::FRAC_PI_2 * (step as f64 / DOME_STEPS as f64);
        let (sp, cp) = phi.sin_cos();
        let next: Vec<usize> = offsets
            .iter()
            .map(|&off| m.add_vert(center + off * cp + outward_dir * (cap_r * sp)))
            .collect();
        for j in 0..np {
            let nj = (j + 1) % np;
            let quad = if is_start {
                smallvec![next[j], prev[j], prev[nj], next[nj]]
            } else {
                smallvec![prev[j], next[j], next[nj], prev[nj]]
            };
            m.add_face(quad, op_id, Some(tag));
        }
        prev = next;
    }
    let pole = m.add_vert(center + outward_dir * cap_r);
    for j in 0..np {
        let nj = (j + 1) % np;
        let tri = if is_start {
            smallvec![pole, prev[j], prev[nj]]
        } else {
            smallvec![prev[j], pole, prev[nj]]
        };
        m.add_face(tri, op_id, Some(tag));
    }
}

/// Advanced 3D rail sweep supporting linear taper (`scale_end`) and progressive twist (`twist_deg`).
pub fn make_sweep_advanced(
    profile_2d: &[(f64, f64)],
    path: &[Vec3],
    scale_end: f64,
    twist_deg: f64,
    closed: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    make_sweep_advanced_with_up(profile_2d, path, scale_end, twist_deg, closed, None, op_id)
}

/// Advanced 3D rail sweep supporting linear taper (`scale_end`), progressive twist (`twist_deg`),
/// and an optional upright reference direction `up`.
pub fn make_sweep_advanced_with_up(
    profile_2d: &[(f64, f64)],
    path: &[Vec3],
    scale_end: f64,
    twist_deg: f64,
    closed: bool,
    up: Option<Vec3>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    make_sweep_advanced_ex(
        profile_2d,
        path,
        scale_end,
        None,
        twist_deg,
        closed,
        up,
        SweepCap::Flat,
        op_id,
    )
}

/// How many corners further on each corner of `prof` lies once it is turned by `twist` radians.
fn profile_shift(prof: &[Pt2], twist: f64) -> Result<usize, String> {
    let (s, c) = twist.sin_cos();
    let turned: Vec<Pt2> = prof.iter().map(|&(x, y)| (x * c - y * s, x * s + y * c)).collect();
    let size = prof.iter().map(|p| p.0.hypot(p.1)).fold(0.0, f64::max);
    let n = prof.len();
    (0..n)
        .find(|k| {
            turned.iter().enumerate().all(|(j, p)| {
                let q = prof[(j + k) % n];
                (p.0 - q.0).hypot(p.1 - q.1) <= 1e-6 * size
            })
        })
        .ok_or_else(|| {
            format!(
                "sweep: a closed path needs a twist that brings the profile back onto itself, such as 360 (got {})",
                twist.to_degrees()
            )
        })
}

/// Full-featured 3D rail sweep supporting PCHIP `scales`, zero-scale watertight apexes,
/// linear taper (`scale_end` down to `0`), progressive twist, upright reference `up`, and
/// `flat`/`round`/`round_tip` end caps.
#[expect(
    clippy::too_many_arguments,
    reason = "sweep configuration combines profile, path, taper/scales, twist, upright frame, cap style, and op_id"
)]
pub fn make_sweep_advanced_ex(
    profile_2d: &[(f64, f64)],
    path: &[Vec3],
    scale_end: f64,
    scales: Option<&[f64]>,
    twist_deg: f64,
    closed: bool,
    up: Option<Vec3>,
    cap: SweepCap,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if profile_2d.len() < 3 {
        return Err("sweep requires >= 3 profile points".into());
    }
    if path.len() < 2 {
        return Err("sweep requires >= 2 path points".into());
    }
    if path.len() > 256 {
        return Err("sweep path exceeds 256 points".into());
    }
    if profile_2d
        .iter()
        .any(|&(x, y)| !x.is_finite() || !y.is_finite())
    {
        return Err("sweep profile contains non-finite coordinates".into());
    }
    if path.iter().any(|p| !p.is_finite()) {
        return Err("sweep path contains non-finite coordinates".into());
    }
    let mut prof = profile_2d.to_vec();
    let area = poly_area_2d(&prof);
    if !area.is_finite() || area.abs() <= 1e-12 {
        return Err("sweep requires a non-degenerate 2D profile with non-zero area".into());
    }
    if area < 0.0 {
        prof.reverse();
    }
    let n = path.len();
    let ring_scales = if let Some(sc_list) = scales {
        eval_pchip_scales(sc_list, n, closed, "sweep")?
    } else {
        if !scale_end.is_finite() || scale_end < 0.0 {
            return Err(format!(
                "sweep scale_end must be finite and >= 0 (got {scale_end})"
            ));
        }
        let sc_end = scale_end.min(100.0);
        if closed && sc_end <= 1e-6 {
            return Err("sweep: closed loop requires scale_end > 0".into());
        }
        (0..n)
            .map(|i| {
                let u = (i as f64) / ((n - 1).max(1) as f64);
                (1.0 + (sc_end - 1.0) * u).max(0.0)
            })
            .collect()
    };

    let start_apex = !closed && ring_scales[0] <= 1e-6;
    let end_apex = !closed && ring_scales[n - 1] <= 1e-6;
    if start_apex && end_apex && n < 3 {
        return Err("sweep cannot taper both endpoints to 0 on a 2-point path".into());
    }

    let mut m = PolyMesh::new();
    let twist_rad = twist_deg.to_radians();
    // On a loop the twisted profile must land on itself, each corner on the one `shift` further on.
    let shift = if closed { profile_shift(&prof, twist_rad)? } else { 0 };
    let twist_spans = if closed { n } else { n - 1 };
    let rings = crate::primitives::add_sweep_rings(
        &mut m,
        path,
        closed,
        Vec3::Z,
        up,
        "sweep",
        &|i| {
            if (i == 0 && start_apex) || (i == n - 1 && end_apex) {
                return vec![(0.0, 0.0)];
            }
            let u = (i as f64) / (twist_spans.max(1) as f64);
            let sc = ring_scales[i];
            let (st, ct) = (twist_rad * u).sin_cos();
            prof.iter()
                .map(|&(px, py)| ((px * ct - py * st) * sc, (px * st + py * ct) * sc))
                .collect()
        },
    )?;

    let seg_count = if closed { n } else { n - 1 };
    let np = prof.len();
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        let a_apex = rings[i].len() == 1;
        let b_apex = rings[ni].len() == 1;
        let turned = if ni == 0 { shift } else { 0 };
        for j in 0..np {
            let nj = (j + 1) % np;
            let (to, to_next) = ((j + turned) % np, (nj + turned) % np);
            if a_apex {
                m.add_face(
                    smallvec![rings[i][0], rings[ni][j], rings[ni][nj]],
                    op_id,
                    Some("sweep"),
                );
            } else if b_apex {
                m.add_face(
                    smallvec![rings[i][j], rings[ni][0], rings[i][nj]],
                    op_id,
                    Some("sweep"),
                );
            } else {
                m.add_face(
                    smallvec![rings[i][j], rings[ni][to], rings[ni][to_next], rings[i][nj]],
                    op_id,
                    Some("sweep"),
                );
            }
        }
    }
    if !closed {
        if !start_apex {
            if cap == SweepCap::Round {
                let d_start = (path[0] - path[1]).normalized();
                add_round_cap(&mut m, &rings[0], path[0], d_start, true, op_id, "cap_start");
            } else {
                let start_cap: SmallVec<[usize; 4]> = rings[0].iter().copied().collect();
                m.add_face(start_cap, op_id, Some("cap_start"));
            }
        }
        if !end_apex {
            if matches!(cap, SweepCap::Round | SweepCap::RoundTip) {
                let d_end = (path[n - 1] - path[n - 2]).normalized();
                add_round_cap(
                    &mut m,
                    &rings[n - 1],
                    path[n - 1],
                    d_end,
                    false,
                    op_id,
                    "cap_end",
                );
            } else {
                let end_cap: SmallVec<[usize; 4]> = rings[n - 1].iter().rev().copied().collect();
                m.add_face(end_cap, op_id, Some("cap_end"));
            }
        }
    }
    m.ensure_outward_winding();
    crate::primitives::tag_sweep_or_loft_planar_surfaces(&mut m);
    Ok(m)
}

/// Tapered / capped 3D circular tube supporting `scale_end` (down to `0`), PCHIP `scales`,
/// and `flat` / `round` / `round_tip` end caps.
#[expect(
    clippy::too_many_arguments,
    reason = "tapered tube mirrors make_tube arguments plus scale_end, scales, and cap style"
)]
pub fn make_tube_tapered(
    points: &[Vec3],
    radius: f64,
    ring_segs: usize,
    closed: bool,
    scale_end: f64,
    scales: Option<&[f64]>,
    cap: SweepCap,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if !radius.is_finite() || radius <= 1e-9 {
        return Err(format!("tube requires radius > 0 (got {radius})"));
    }
    if points.len() < 2 {
        return Err("tube requires at least 2 path points".into());
    }
    if points.len() > 256 {
        return Err("tube path exceeds maximum of 256 points".into());
    }
    if let Some(bad) = points.iter().position(|p| !p.is_finite()) {
        return Err(format!("tube: path point {bad} is not finite"));
    }
    let same_tol_sq = (radius * 1e-6).powi(2);
    let mut cleaned: Vec<Vec3> = Vec::with_capacity(points.len());
    for &p in points {
        if cleaned.last().is_none_or(|q| (p - *q).len_sq() > same_tol_sq) {
            cleaned.push(p);
        }
    }
    let mut closed = closed;
    if cleaned.len() >= 3 && (cleaned[0] - cleaned[cleaned.len() - 1]).len_sq() <= same_tol_sq {
        cleaned.pop();
        closed = true;
    }
    if cleaned.len() < 2 || (closed && cleaned.len() < 3) {
        return Err(format!(
            "tube: path has only {} distinct point(s) after removing repeats (need 2, or 3 for a closed loop)",
            cleaned.len()
        ));
    }
    let ring_segs = ring_segs.clamp(6, crate::primitives::MAX_CHORD_SEGS);
    let circle: Vec<(f64, f64)> = (0..ring_segs)
        .map(|j| {
            let a = std::f64::consts::TAU * (j as f64) / (ring_segs as f64);
            let (s, c) = a.sin_cos();
            (radius * c, radius * s)
        })
        .collect();
    make_sweep_advanced_ex(
        &circle,
        &cleaned,
        scale_end,
        scales,
        0.0,
        closed,
        None,
        cap,
        op_id,
    )
}

/// Evaluate a centripetal Catmull-Rom spline (`alpha = 0.5`) through `pts` (#340, #247).
/// Passes directly through every input control point without cusp overshoot.
pub fn eval_catmull_rom_3d(pts: &[Vec3], segs_per_span: usize, closed: bool) -> Result<Vec<Vec3>, String> {
    if pts.len() < 2 {
        return Err("spline requires at least 2 points".into());
    }
    if pts.len() > 256 {
        return Err("spline exceeds 256 control points".into());
    }
    if pts.iter().any(|p| !p.is_finite()) {
        return Err("spline control points must be finite".into());
    }
    if pts.len() == 2 {
        let s = segs_per_span.clamp(2, 64);
        return Ok((0..=s)
            .map(|i| {
                let t = i as f64 / s as f64;
                pts[0] * (1.0 - t) + pts[1] * t
            })
            .collect());
    }
    let s = segs_per_span.clamp(2, 64);
    let n = pts.len();
    let spans = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(spans * s + 1);

    let knot_dt = |a: Vec3, b: Vec3| -> f64 { (b - a).len().sqrt().max(1e-6) };
    let cr_eval = |p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f64| -> Vec3 {
        let t0 = 0.0;
        let t1 = t0 + knot_dt(p0, p1);
        let t2 = t1 + knot_dt(p1, p2);
        let t3 = t2 + knot_dt(p2, p3);
        let t = t1 + u * (t2 - t1);
        let a1 = p0 * ((t1 - t) / (t1 - t0)) + p1 * ((t - t0) / (t1 - t0));
        let a2 = p1 * ((t2 - t) / (t2 - t1)) + p2 * ((t - t1) / (t2 - t1));
        let a3 = p2 * ((t3 - t) / (t3 - t2)) + p3 * ((t - t2) / (t3 - t2));
        let b1 = a1 * ((t2 - t) / (t2 - t0)) + a2 * ((t - t0) / (t2 - t0));
        let b2 = a2 * ((t3 - t) / (t3 - t1)) + a3 * ((t - t1) / (t3 - t1));
        b1 * ((t2 - t) / (t2 - t1)) + b2 * ((t - t1) / (t2 - t1))
    };

    for i in 0..spans {
        let (p0, p1, p2, p3) = if closed {
            (
                pts[(i + n - 1) % n],
                pts[i],
                pts[(i + 1) % n],
                pts[(i + 2) % n],
            )
        } else {
            let p1 = pts[i];
            let p2 = pts[i + 1];
            let p0 = if i == 0 { p1 * 2.0 - p2 } else { pts[i - 1] };
            let p3 = if i + 2 < n { pts[i + 2] } else { p2 * 2.0 - p1 };
            (p0, p1, p2, p3)
        };
        let end = if !closed && i + 1 == spans { s } else { s - 1 };
        for k in 0..=end {
            let u = k as f64 / s as f64;
            out.push(cr_eval(p0, p1, p2, p3, u));
        }
    }
    Ok(out)
}

/// 2D superellipse profile `(|x|/a)^n + (|y|/b)^n = 1` (#780).
pub fn make_superellipse_2d(a: f64, b: f64, exp_n: f64, segs: usize) -> Result<Vec<(f64, f64)>, String> {
    if !a.is_finite() || a <= 1e-9 || !b.is_finite() || b <= 1e-9 {
        return Err(format!("superellipse: semi-axes must be finite and > 0 (got a={a}, b={b})"));
    }
    if !exp_n.is_finite() || exp_n <= 0.1 || exp_n > 64.0 {
        return Err(format!("superellipse: exponent n must be in (0.1, 64] (got {exp_n})"));
    }
    let segs = segs.clamp(8, 256);
    let p = 2.0 / exp_n;
    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let t = std::f64::consts::TAU * (i as f64) / (segs as f64);
        let (s, c) = t.sin_cos();
        let x = a * c.signum() * c.abs().powf(p);
        let y = b * s.signum() * s.abs().powf(p);
        pts.push((x, y));
    }
    Ok(pts)
}

/// 2D almond/lens profile of total length `a` along X and total width `b` along Y (#780).
pub fn make_lens_2d(a: f64, b: f64, segs: usize) -> Result<Vec<(f64, f64)>, String> {
    if !a.is_finite() || a <= 1e-9 || !b.is_finite() || b <= 1e-9 {
        return Err(format!("lens: length a and width b must be finite and > 0 (got a={a}, b={b})"));
    }
    let half_l = a * 0.5;
    let half_w = b * 0.5;
    let half_segs = (segs / 2).clamp(4, 128);
    // Circular arc passing through (-half_l, 0), (0, +half_w), (+half_l, 0):
    // radius R = (half_l^2 + half_w^2) / (2 * half_w), center at (0, half_w - R).
    let r = (half_l * half_l + half_w * half_w) / (2.0 * half_w);
    let cy = half_w - r;
    let theta_max = (half_l / r).clamp(-1.0, 1.0).asin();
    let mut pts = Vec::with_capacity(half_segs * 2);
    // Bottom arc from (-half_l, 0) to (+half_l, 0) (CCW)
    for i in 0..half_segs {
        let u = (i as f64) / (half_segs as f64);
        let ang = -theta_max + 2.0 * theta_max * u;
        let x = r * ang.sin();
        let y = -(r * ang.cos() + cy);
        pts.push((x, y));
    }
    // Top arc from (+half_l, 0) back to (-half_l, 0) (CCW)
    for i in 0..half_segs {
        let u = (i as f64) / (half_segs as f64);
        let ang = theta_max - 2.0 * theta_max * u;
        let x = r * ang.sin();
        let y = r * ang.cos() + cy;
        pts.push((x, y));
    }
    Ok(pts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SketchPlane {
    /// Sketch `(x, y)`, extrude along `Z` (`(u, v, w) -> (u, v, w)`).
    #[default]
    Xy,
    /// Side profile sketch `(x, z)`, extrude along `Y` (`(u, v, w) -> (u, w, v)`).
    Xz,
    /// Front/end profile sketch `(y, z)`, extrude along `X` (`(u, v, w) -> (w, u, v)`).
    Yz,
}

impl SketchPlane {
    /// Parse a plane name (`"xy"`, `"xz"`, or `"yz"`, case-insensitive).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "xy" => Ok(Self::Xy),
            "xz" => Ok(Self::Xz),
            "yz" => Ok(Self::Yz),
            other => Err(format!(
                "invalid plane '{other}' (expected \"xy\", \"xz\", or \"yz\")"
            )),
        }
    }
}

/// Reorient an XY-extruded mesh onto `plane` without flipping the extrusion axis sign,
/// keeping outward face winding, semantic cap tags, and analytic plane surfaces exact.
pub fn orient_extrude_2d_plane(mesh: &mut PolyMesh, plane: SketchPlane) {
    match plane {
        SketchPlane::Xy => return,
        SketchPlane::Xz => {
            for v in &mut mesh.verts {
                *v = Vec3::new(v.x, v.z, v.y);
            }
            // Swapping Y and Z has determinant -1; reverse loops to keep outward winding.
            for f in &mut mesh.faces {
                f.verts.reverse();
            }
        }
        SketchPlane::Yz => {
            // Cyclic permutation (x, y, z) -> (z, x, y) has determinant +1.
            for v in &mut mesh.verts {
                *v = Vec3::new(v.z, v.x, v.y);
            }
        }
    }
    mesh.ensure_outward_winding();
    mesh.surfaces.clear();
    for fi in 0..mesh.faces.len() {
        let fnrm = mesh.face_normal(fi);
        let is_cap = mesh.faces[fi].has_tag("top") || mesh.faces[fi].has_tag("bottom");
        if is_cap {
            let new_tag = match plane {
                SketchPlane::Xy => unreachable!(),
                SketchPlane::Xz => {
                    if fnrm.y < 0.0 {
                        "front"
                    } else {
                        "back"
                    }
                }
                SketchPlane::Yz => {
                    if fnrm.x < 0.0 {
                        "left"
                    } else {
                        "right"
                    }
                }
            };
            mesh.faces[fi].tags.clear();
            mesh.faces[fi].tags.push(crate::mesh::Tag::from(new_tag));
        }
        if fnrm.len_sq() > 0.5 {
            let p0 = mesh.verts[mesh.faces[fi].verts[0]];
            let sid = mesh.add_surface(AnalyticSurface::plane(p0, fnrm));
            mesh.faces[fi].surface = Some(SurfaceRef::new(sid, true));
        } else {
            mesh.faces[fi].surface = None;
        }
    }
}

/// Round corners of a 2D polygon or open polyline with tangent circular arcs (`segs=1` produces a chamfer).
///
/// Each input element is `(x, y, radius)` where `radius == 0` keeps that corner sharp.
/// Adjacent fillet trims sharing an edge are proportionally clamped so arcs never overlap or self-intersect.
pub fn fillet_2d_per_corner(
    pts_in: &[(f64, f64, f64)],
    segs: usize,
    closed: bool,
) -> Result<Vec<(f64, f64)>, String> {
    if pts_in.len() > 512 {
        return Err(format!(
            "fillet2d input length ({}) exceeds limit (512)",
            pts_in.len()
        ));
    }
    let mut pts: Vec<(f64, f64, f64)> = Vec::with_capacity(pts_in.len());
    for &(x, y, r) in pts_in {
        if !x.is_finite() || !y.is_finite() || !r.is_finite() {
            return Err("fillet2d requires finite coordinates and radii".into());
        }
        if r < 0.0 {
            return Err(format!("fillet2d radius must be >= 0 (got {r})"));
        }
        if let Some(last) = pts.last() {
            if (x - last.0).hypot(y - last.1) <= 1e-9 {
                continue;
            }
        }
        pts.push((x, y, r));
    }
    if closed && pts.len() > 1 {
        let first = pts[0];
        if let Some(last) = pts.last() {
            if (first.0 - last.0).hypot(first.1 - last.1) <= 1e-9 {
                pts.pop();
            }
        }
    }
    let min_pts = if closed { 3 } else { 2 };
    if pts.len() < min_pts {
        return Err(format!(
            "fillet2d requires at least {min_pts} distinct 2D points (got {})",
            pts.len()
        ));
    }
    let n = pts.len();
    if !closed && n == 2 {
        return Ok(pts.into_iter().map(|(x, y, _)| (x, y)).collect());
    }
    let segs = segs.clamp(1, 64);

    let mut d_req = vec![0.0f64; n];
    let mut half_thetas = vec![0.0f64; n];
    let mut u1s = vec![(0.0f64, 0.0f64); n];
    let mut u2s = vec![(0.0f64, 0.0f64); n];

    for i in 0..n {
        if !closed && (i == 0 || i == n - 1) {
            continue;
        }
        let r = pts[i].2;
        if r <= 1e-9 {
            continue;
        }
        let prev = pts[(i + n - 1) % n];
        let curr = pts[i];
        let next = pts[(i + 1) % n];
        let v1 = (prev.0 - curr.0, prev.1 - curr.1);
        let v2 = (next.0 - curr.0, next.1 - curr.1);
        let l1 = v1.0.hypot(v1.1);
        let l2 = v2.0.hypot(v2.1);
        if l1 <= 1e-9 || l2 <= 1e-9 {
            continue;
        }
        let u1 = (v1.0 / l1, v1.1 / l1);
        let u2 = (v2.0 / l2, v2.1 / l2);
        let cross = u1.0 * u2.1 - u1.1 * u2.0;
        if cross.abs() <= 1e-9 {
            continue;
        }
        let dot = (u1.0 * u2.0 + u1.1 * u2.1).clamp(-1.0, 1.0);
        let half_theta = 0.5 * dot.acos();
        let tan_half = half_theta.tan();
        if tan_half <= 1e-9 {
            continue;
        }
        d_req[i] = r / tan_half;
        half_thetas[i] = half_theta;
        u1s[i] = u1;
        u2s[i] = u2;
    }

    // Clamp adjacent corner trims proportionally against every shared edge so arcs never overlap.
    let mut d_eff = d_req.clone();
    let edge_count = if closed { n } else { n - 1 };
    for e in 0..edge_count {
        let i = e;
        let j = (e + 1) % n;
        let edge_len = (pts[j].0 - pts[i].0).hypot(pts[j].1 - pts[i].1);
        let sum = d_req[i] + d_req[j];
        let budget = edge_len * (1.0 - 1e-4);
        if sum > budget && sum > 1e-12 {
            let scale = budget / sum;
            d_eff[i] = d_eff[i].min(d_req[i] * scale);
            d_eff[j] = d_eff[j].min(d_req[j] * scale);
        }
    }

    let mut out: Vec<(f64, f64)> = Vec::with_capacity(n * (segs + 1));
    let push_pt = |out: &mut Vec<(f64, f64)>, p: (f64, f64)| {
        if let Some(&last) = out.last() {
            if (p.0 - last.0).hypot(p.1 - last.1) <= 1e-9 {
                return;
            }
        }
        out.push(p);
    };

    for i in 0..n {
        let curr = (pts[i].0, pts[i].1);
        let d = d_eff[i];
        if d <= 1e-9 {
            push_pt(&mut out, curr);
            continue;
        }
        let u1 = u1s[i];
        let u2 = u2s[i];
        let r_eff = d * half_thetas[i].tan();
        let bis_raw = (u1.0 + u2.0, u1.1 + u2.1);
        let bis_len = bis_raw.0.hypot(bis_raw.1);
        if r_eff <= 1e-9 || bis_len <= 1e-12 {
            push_pt(&mut out, curr);
            continue;
        }
        let t1 = (curr.0 + u1.0 * d, curr.1 + u1.1 * d);
        let t2 = (curr.0 + u2.0 * d, curr.1 + u2.1 * d);
        let bis = (bis_raw.0 / bis_len, bis_raw.1 / bis_len);
        let dist_c = d.hypot(r_eff);
        let cx = curr.0 + bis.0 * dist_c;
        let cy = curr.1 + bis.1 * dist_c;
        let a1 = (t1.1 - cy).atan2(t1.0 - cx);
        let a2 = (t2.1 - cy).atan2(t2.0 - cx);
        let mut da = a2 - a1;
        while da <= -std::f64::consts::PI {
            da += 2.0 * std::f64::consts::PI;
        }
        while da > std::f64::consts::PI {
            da -= 2.0 * std::f64::consts::PI;
        }
        for k in 0..=segs {
            let p = if k == 0 {
                t1
            } else if k == segs {
                t2
            } else {
                let a = a1 + da * (k as f64 / segs as f64);
                (cx + r_eff * a.cos(), cy + r_eff * a.sin())
            };
            push_pt(&mut out, p);
        }
    }

    if closed && out.len() > 1 {
        let first = out[0];
        if let Some(&last) = out.last() {
            if (first.0 - last.0).hypot(first.1 - last.1) <= 1e-9 {
                out.pop();
            }
        }
    }
    if out.len() > 4096 {
        return Err(format!(
            "fillet2d output length ({}) exceeds limit (4096)",
            out.len()
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circle of n/2 points followed by n/2 points just inside it, each under
    /// one rim point. Every rim corner then holds an inner point, so plain ear
    /// clipping scans most of the polygon for each corner: about n^3 work.
    fn rim_with_inset_copy(n: usize) -> Vec<(f64, f64)> {
        let h = n / 2;
        let step = std::f64::consts::TAU / h as f64;
        let inset = 1.0 - (1.0 - step.cos()) / 4.0;
        let mut pts = Vec::with_capacity(n);
        for r in [1.0, inset] {
            for i in 0..h {
                let t = step * i as f64;
                pts.push((r * t.cos(), r * t.sin()));
            }
        }
        pts
    }

    // FORMA-0038: bridging 800 holes once cost H*N^2 (4.6 s); it must stay near linear per hole.
    #[test]
    fn many_holes_bridge_quickly_and_cover_the_region() {
        let outer = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let mut holes: Vec<HoleLoop2d> = Vec::new();
        let mut next = outer.len();
        for i in 0..40 {
            for j in 0..20 {
                let (x, y) = (2.0 + 2.4 * i as f64, 2.0 + 4.8 * j as f64);
                let pts = vec![(x, y), (x, y + 1.0), (x + 1.0, y + 1.0), (x + 1.0, y)];
                holes.push((pts, (next..next + 4).collect()));
                next += 4;
            }
        }
        let mut all: Vec<(f64, f64)> = outer.to_vec();
        all.extend(holes.iter().flat_map(|(p, _)| p.iter().copied()));
        let start = std::time::Instant::now();
        let tris = triangulate_polygon_with_holes_2d(&outer, &[0, 1, 2, 3], &holes, &mut { BRIDGE_SEARCH_BUDGET });
        let elapsed = start.elapsed();
        assert_eq!(tris.len(), all.len() + 2 * holes.len() - 2, "triangle count");
        let area: f64 = tris.iter().map(|t| poly_area_2d(&[all[t[0]], all[t[1]], all[t[2]]])).sum();
        assert!((area - 9200.0).abs() < 1e-6, "covered area {area}, want 9200");
        assert!(elapsed.as_secs_f64() < 2.0, "800 holes took {elapsed:?}");
    }

    // FORMA-0038: overlapping holes fail the ray-cast check every time; the fallback search
    // must stop at its budget rather than cost H*N^2.
    #[test]
    fn overlapping_holes_stop_at_the_search_budget() {
        let outer = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let holes: Vec<HoleLoop2d> = (0..800)
            .map(|k| {
                let x = 10.0 + 0.01 * k as f64;
                let pts = vec![(x, 10.0), (x, 90.0), (x + 50.0, 90.0), (x + 50.0, 10.0)];
                (pts, (4 + 4 * k..8 + 4 * k).collect())
            })
            .collect();
        let start = std::time::Instant::now();
        let _ = triangulate_polygon_with_holes_2d(&outer, &[0, 1, 2, 3], &holes, &mut { BRIDGE_SEARCH_BUDGET });
        let elapsed = start.elapsed();
        assert!(elapsed.as_secs_f64() < 2.0, "800 overlapping holes took {elapsed:?}");
    }

    // FORMA-0031: a crafted outline must not cost more than a small multiple of n^2.
    #[test]
    fn ear_clip_work_is_bounded_on_crafted_polygon() {
        let n = 512;
        let poly = rim_with_inset_copy(n);
        let idx: Vec<usize> = (0..n).collect();
        let (tris, steps) = ear_clip_2d_counted(&poly, &idx);
        let limit = 10 * (n as u64) * (n as u64);
        assert!(steps <= limit, "ear_clip_2d ran {steps} steps on {n} points, limit {limit}");
        assert!(!tris.is_empty() && tris.len() <= n - 2, "got {} triangles", tris.len());
    }

    /// A "C" of radius `r` and wall `wall`: `segs` points on the outer arc, then
    /// `segs` back along the inner arc, leaving a gap of 0.2 rad.
    fn thin_c(r: f64, wall: f64, segs: usize) -> Vec<(f64, f64)> {
        let span = std::f64::consts::TAU - 0.2;
        let arc = |rad: f64, i: usize| {
            let t = 0.1 + span * i as f64 / (segs - 1) as f64;
            (rad * t.cos(), rad * t.sin())
        };
        let mut pts: Vec<(f64, f64)> = (0..segs).map(|i| arc(r, i)).collect();
        pts.extend((0..segs).rev().map(|i| arc(r - wall, i)));
        pts
    }

    // FORMA-0031 review (hearth): a thin wall must still triangulate exactly, never
    // into triangles that cover more than the outline.
    #[test]
    fn ear_clip_covers_a_thin_c_exactly() {
        for (r, wall, segs) in [
            (10.0, 0.01, 64),
            (10.0, 0.02, 200),
            (10.0, 0.01, 400),
            (100.0, 0.2, 64),
            (10.0, 1e-4, 1000),
        ] {
            let poly = thin_c(r, wall, segs);
            let n = poly.len();
            let idx: Vec<usize> = (0..n).collect();
            let (tris, steps) = ear_clip_2d_counted(&poly, &idx);
            // Measured at 0.5 n^2 for every wall: the cost must not grow as the wall thins.
            assert!(steps <= (n * n) as u64, "r={r} wall={wall} segs={segs}: {steps} steps");
            let covered: f64 = tris
                .iter()
                .map(|t| cross2d(poly[t[0]], poly[t[1]], poly[t[2]]).abs() * 0.5)
                .sum();
            let want = poly_area_2d(&poly).abs();
            assert_eq!(tris.len(), n - 2, "r={r} wall={wall} segs={segs}");
            assert!(
                (covered - want).abs() <= want * 1e-9,
                "r={r} wall={wall} segs={segs}: covered {covered}, outline {want}"
            );
        }
    }

    #[test]
    fn ear_clip_triangulates_a_plain_circle_fully() {
        let n = 512;
        let poly: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                let t = std::f64::consts::TAU * i as f64 / n as f64;
                (t.cos(), t.sin())
            })
            .collect();
        let idx: Vec<usize> = (0..n).collect();
        let (tris, _) = ear_clip_2d_counted(&poly, &idx);
        assert_eq!(tris.len(), n - 2);
    }

    // FORMA-0036: with no ear left, the old fallback cut the widest corner unchecked,
    // which can lie outside the outline. A clockwise square has no ear, and no
    // triangle cut from it is wound the way the outline is, so nothing may come back.
    #[test]
    fn ear_clip_cuts_no_triangle_it_cannot_check() {
        let cw = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)];
        let (tris, _) = ear_clip_2d_counted(&cw, &[0, 1, 2, 3]);
        assert!(tris.is_empty(), "cut {tris:?} from a clockwise square");
    }
}

#[cfg(test)]
mod p25_curves_tests {
    use super::*;
    use crate::invariants::MeshInvariants;
    use std::f64::consts::TAU;

    #[test]
    fn sorted_hole_bridge_and_stack_nurbs_preserve_exact_geometry() {
        let outer: Vec<(f64, f64)> = (0..32)
            .map(|i| {
                let a = TAU * (i as f64) / 32.0;
                (6.0 * a.cos(), 6.0 * a.sin())
            })
            .collect();
        let holes: Vec<Vec<(f64, f64)>> = (0..6)
            .map(|h| {
                let ha = TAU * (h as f64) / 6.0;
                let (cx, cy) = (3.5 * ha.cos(), 3.5 * ha.sin());
                (0..16)
                    .map(|j| {
                        let a = TAU * (j as f64) / 16.0;
                        (cx + 0.6 * a.cos(), cy + 0.6 * a.sin())
                    })
                    .collect()
            })
            .collect();
        let mesh = make_extrude_2d_with_holes(&outer, &holes, 0.0, 2.0, 1).expect("extrude");
        let inv = MeshInvariants::compute(&mesh);
        assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.genus == 6);
        let expected_vol = 2.0 * (poly_area_2d(&outer).abs() - holes.iter().map(|h| poly_area_2d(h).abs()).sum::<f64>());
        assert!((inv.volume - expected_vol).abs() < 1e-6);

        let ctrl: Vec<Vec3> = (0..12)
            .map(|i| Vec3::new(i as f64, (i as f64 * 0.4).sin(), (i as f64 * 0.2).cos()))
            .collect();
        let weights = vec![1.0, 1.5, 0.8, 1.2, 1.0, 2.0, 1.0, 0.7, 1.3, 1.0, 1.1, 1.0];
        for deg in 1..=5 {
            let pts = eval_nurbs_3d(&ctrl, Some(&weights), deg, 32).expect("nurbs");
            assert_eq!(pts.len(), 33);
            assert!((pts[0] - ctrl[0]).len() < 1e-9);
            assert_eq!(pts[32], ctrl[11]);
            assert!(pts.iter().all(|p| p.is_finite()));
        }
    }
}
