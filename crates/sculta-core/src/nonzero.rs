//! Resolves glyph contours that cross themselves or each other, or touch along part
//! of an edge, into simple loops that do not overlap, under the non-zero fill rule
//! fonts use: the boundary between filled and empty, with the filled side on the left
//! (outlines counter-clockwise, holes clockwise).

use std::collections::{HashMap, HashSet};
use crate::sorting::SharedSort;

type Pt = (f64, f64);
type Key = (i64, i64);
/// For each edge, the points where it is cut, with their fraction along it.
type Cuts = Vec<Vec<(f64, Pt)>>;

/// Pair tests, distance tests, winding samples and trace steps for one text's
/// glyphs together. A tangled real glyph needs a few million; past this, glyphs keep
/// their contours as they are. text3d gives extrude2d's retry at crossings a second
/// budget of the same size.
pub(crate) const MAX_TEXT_STEPS: u64 = 50_000_000;

/// The non-zero boundary of `contours` as simple loops, or `None` when no two edges
/// cross, overlap or touch mid-edge (the contours are then left as they are), or when
/// `steps` (the text's remaining budget, spent here) runs out. `eps` is the distance
/// under which two points are one; points are snapped to a grid of that size.
pub(crate) fn untangle(contours: &[Vec<Pt>], eps: f64, steps: &mut u64) -> Option<Vec<Vec<Pt>>> {
    let edges: Vec<(Pt, Pt)> = contours
        .iter()
        .flat_map(|c| (0..c.len()).map(move |i| (c[i], c[(i + 1) % c.len()])))
        .filter(|(a, b)| a != b)
        .collect();
    let cuts = find_cuts(&edges, eps, steps)?;
    let snap = |p: Pt| -> Key { ((p.0 / eps).round() as i64, (p.1 / eps).round() as i64) };
    let point = |k: Key| -> Pt { (k.0 as f64 * eps, k.1 as f64 * eps) };

    // Each edge, split at its cuts, as pieces between snapped points. The pieces keep
    // the edges' direction and number, so winding is counted on them: the side samples
    // below are measured from the same lines they are tested against.
    let mut pieces: Vec<(Key, Key)> = Vec::new();
    for (&(a, b), mut c) in edges.iter().zip(cuts) {
        c.sort_shared_by(|x, y| x.0.total_cmp(&y.0));
        let mut prev = snap(a);
        for k in c.into_iter().map(|(_, p)| snap(p)).chain([snap(b)]) {
            if k != prev {
                pieces.push((prev, k));
                prev = k;
            }
        }
    }
    // Two winding samples per piece, each over every piece: charged up front, so a
    // glyph past the budget is refused before anything is built for it.
    let n = pieces.len() as u64;
    spend(steps, n.saturating_mul(n).saturating_mul(2))?;
    let lines: Vec<(Pt, Pt)> = pieces.iter().map(|&(a, b)| (point(a), point(b))).collect();
    let grid = Grid::new(&lines, steps)?;

    // Keep a piece where filled meets empty, turned so the filled side is on its left.
    let mut kept: Vec<(Key, Key)> = Vec::new();
    let mut seen: HashSet<(Key, Key)> = HashSet::new();
    for (i, &(ka, kb)) in pieces.iter().enumerate() {
        let (a, b) = lines[i];
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let m = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
        // Sample no farther out than half the way to any other piece, so the sample
        // stays in the face beside this one.
        let mut room = 0.25 * len;
        grid.near(m, room, steps, |j| {
            let (kc, kd) = pieces[j];
            if j != i && (kc, kd) != (ka, kb) && (kc, kd) != (kb, ka) {
                room = room.min(0.5 * dist_to_seg(m, lines[j].0, lines[j].1));
            }
        })?;
        if room <= 0.0 {
            return None;
        }
        let n = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
        let left = winding(&lines, (m.0 + room * n.0, m.1 + room * n.1)) != 0;
        let right = winding(&lines, (m.0 - room * n.0, m.1 - room * n.1)) != 0;
        let piece = match (left, right) {
            (true, false) => (ka, kb),
            (false, true) => (kb, ka),
            _ => continue,
        };
        if seen.insert(piece) {
            kept.push(piece);
        }
    }

    let loops = trace_loops(&kept, steps)?;
    Some(
        loops
            .into_iter()
            .flat_map(split_at_repeats)
            .map(|l| l.into_iter().map(point).collect())
            .collect(),
    )
}

/// Takes `n` steps from the budget, or `None` if it cannot.
fn spend(steps: &mut u64, n: u64) -> Option<()> {
    *steps = steps.checked_sub(n)?;
    Some(())
}

/// Pieces bucketed by a uniform grid over their bounding boxes, so the pieces near a
/// point are found without testing them all.
struct Grid {
    origin: Pt,
    cell: f64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<usize>>,
}

impl Grid {
    /// Spends a step per cell made and per cell a piece is put in.
    fn new(lines: &[(Pt, Pt)], steps: &mut u64) -> Option<Self> {
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        let mut total = 0.0;
        for &(a, b) in lines {
            lo = (lo.0.min(a.0).min(b.0), lo.1.min(a.1).min(b.1));
            hi = (hi.0.max(a.0).max(b.0), hi.1.max(a.1).max(b.1));
            total += (b.0 - a.0).hypot(b.1 - a.1);
        }
        // About one piece per cell, and at most 512 cells a side.
        let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(f64::MIN_POSITIVE);
        let cell = (total / lines.len().max(1) as f64).max(span / 512.0);
        let cols = ((hi.0 - lo.0) / cell) as usize + 1;
        let rows = ((hi.1 - lo.1) / cell) as usize + 1;
        spend(steps, (cols * rows) as u64)?;
        let mut grid = Self { origin: lo, cell, cols, rows, cells: vec![Vec::new(); cols * rows] };
        for (i, &(a, b)) in lines.iter().enumerate() {
            let (c0, r0) = grid.at((a.0.min(b.0), a.1.min(b.1)));
            let (c1, r1) = grid.at((a.0.max(b.0), a.1.max(b.1)));
            spend(steps, ((c1 - c0 + 1) * (r1 - r0 + 1)) as u64)?;
            for r in r0..=r1 {
                for c in c0..=c1 {
                    grid.cells[r * cols + c].push(i);
                }
            }
        }
        Some(grid)
    }

    fn at(&self, p: Pt) -> (usize, usize) {
        let c = ((p.0 - self.origin.0) / self.cell).max(0.0) as usize;
        let r = ((p.1 - self.origin.1) / self.cell).max(0.0) as usize;
        (c.min(self.cols - 1), r.min(self.rows - 1))
    }

    /// Calls `visit` with each piece in a cell within `radius` of `p` (a piece may
    /// come more than once), spending a step per cell and per piece.
    fn near(&self, p: Pt, radius: f64, steps: &mut u64, mut visit: impl FnMut(usize)) -> Option<()> {
        let (c0, r0) = self.at((p.0 - radius, p.1 - radius));
        let (c1, r1) = self.at((p.0 + radius, p.1 + radius));
        for r in r0..=r1 {
            for c in c0..=c1 {
                let cell = &self.cells[r * self.cols + c];
                spend(steps, 1 + cell.len() as u64)?;
                cell.iter().for_each(|&j| visit(j));
            }
        }
        Some(())
    }
}

/// `ring` cut into loops wherever it passes one point twice, so a hole that touches
/// the outline at a point comes out as its own loop.
fn split_at_repeats(ring: Vec<Key>) -> Vec<Vec<Key>> {
    let mut out = Vec::new();
    let mut todo = vec![ring];
    while let Some(r) = todo.pop() {
        let mut first: HashMap<Key, usize> = HashMap::new();
        let repeat = r.iter().enumerate().find_map(|(j, k)| first.insert(*k, j).map(|i| (i, j)));
        match repeat {
            Some((i, j)) => {
                todo.push(r[i..j].to_vec());
                todo.push(r[j..].iter().chain(&r[..i]).copied().collect());
            }
            None if r.len() >= 3 => out.push(r),
            None => {}
        }
    }
    out
}

/// For each edge, the points (with their position along it) where another edge
/// crosses it or ends on it. `None` when there are none, or past the budget.
fn find_cuts(edges: &[(Pt, Pt)], eps: f64, steps: &mut u64) -> Option<Cuts> {
    let n = edges.len();
    let x_lo = |i: usize| edges[i].0 .0.min(edges[i].1 .0);
    let x_hi = |i: usize| edges[i].0 .0.max(edges[i].1 .0);
    let (y_lo, y_hi) = (
        |e: &(Pt, Pt)| e.0 .1.min(e.1 .1),
        |e: &(Pt, Pt)| e.0 .1.max(e.1 .1),
    );
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_shared_by(|&i, &j| x_lo(i).total_cmp(&x_lo(j)));
    let mut cuts: Cuts = vec![Vec::new(); n];
    // Real glyphs cross a handful of times; a crafted one could cross n^2 / 2 times.
    let max_cuts = 4 * n + 1_000;
    let mut found = 0usize;
    for (oi, &i) in order.iter().enumerate() {
        for &j in &order[oi + 1..] {
            if x_lo(j) > x_hi(i) + eps {
                break;
            }
            spend(steps, 1)?;
            if found > max_cuts {
                return None;
            }
            let (e, f) = (edges[i], edges[j]);
            if y_lo(&f) > y_hi(&e) + eps || y_lo(&e) > y_hi(&f) + eps {
                continue;
            }
            // An end of one edge on the inside of the other (a touch, or an overlap's end).
            let mut touched = false;
            for (from, onto, at) in [(f, e, i), (e, f, j)] {
                for q in [from.0, from.1] {
                    if let Some(t) = inner_param(q, onto, eps) {
                        cuts[at].push((t, q));
                        found += 1;
                        touched = true;
                    }
                }
            }
            if touched {
                continue;
            }
            if let Some((t, u, p)) = proper_crossing(e, f) {
                cuts[i].push((t, p));
                cuts[j].push((u, p));
                found += 1;
            }
        }
    }
    (found > 0).then_some(cuts)
}

/// Where `q` lies on the inside of `seg` (not within `eps` of an end), as a fraction
/// of the way along it.
fn inner_param(q: Pt, seg: (Pt, Pt), eps: f64) -> Option<f64> {
    let (a, b) = seg;
    let d = (b.0 - a.0, b.1 - a.1);
    let len2 = d.0 * d.0 + d.1 * d.1;
    let t = ((q.0 - a.0) * d.0 + (q.1 - a.1) * d.1) / len2;
    let len = len2.sqrt();
    if t * len <= eps || (1.0 - t) * len <= eps {
        return None;
    }
    (dist_to_seg(q, a, b) <= eps).then_some(t)
}

/// The point where two edges cross away from their ends, with its fraction along each.
fn proper_crossing(e: (Pt, Pt), f: (Pt, Pt)) -> Option<(f64, f64, Pt)> {
    let ((a, b), (c, d)) = (e, f);
    let orient = |p: Pt, q: Pt, r: Pt| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (o1, o2) = (orient(a, b, c), orient(a, b, d));
    let (o3, o4) = (orient(c, d, a), orient(c, d, b));
    if !(o1 * o2 < 0.0 && o3 * o4 < 0.0) {
        return None;
    }
    let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
    let den = r.0 * s.1 - r.1 * s.0;
    let (qx, qy) = (c.0 - a.0, c.1 - a.1);
    let t = (qx * s.1 - qy * s.0) / den;
    let u = (qx * r.1 - qy * r.0) / den;
    // The sign tests imply den != 0 only in exact arithmetic.
    if !(t.is_finite() && u.is_finite()) {
        return None;
    }
    // One computed point for both edges, so their pieces meet exactly.
    Some((t, u, (a.0 + t * r.0, a.1 + t * r.1)))
}

fn dist_to_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let len2 = d.0 * d.0 + d.1 * d.1;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - (a.0 + t * d.0)).hypot(p.1 - (a.1 + t * d.1))
}

/// The winding number of the contours' edges around `p`.
fn winding(edges: &[(Pt, Pt)], p: Pt) -> i32 {
    let mut w = 0;
    for &(a, b) in edges {
        let side = (b.0 - a.0) * (p.1 - a.1) - (p.0 - a.0) * (b.1 - a.1);
        if a.1 <= p.1 && b.1 > p.1 && side > 0.0 {
            w += 1;
        } else if b.1 <= p.1 && a.1 > p.1 && side < 0.0 {
            w -= 1;
        }
    }
    w
}

/// Joins directed pieces into closed loops. Where several leave one point, each loop
/// takes the first clockwise from the way it came in, keeping to one filled face: two
/// shapes touching at a point give two loops, but a hole touching the outline gives
/// one loop through that point twice (`split_at_repeats` then cuts it). `None` if
/// a loop cannot close.
fn trace_loops(kept: &[(Key, Key)], steps: &mut u64) -> Option<Vec<Vec<Key>>> {
    let mut leaving: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, &(a, _)) in kept.iter().enumerate() {
        leaving.entry(a).or_default().push(i);
    }
    let angle = |from: Key, to: Key| ((to.1 - from.1) as f64).atan2((to.0 - from.0) as f64);
    let mut used = vec![false; kept.len()];
    let mut loops = Vec::new();
    for start in 0..kept.len() {
        if used[start] {
            continue;
        }
        let mut ring = Vec::new();
        let mut cur = start;
        loop {
            used[cur] = true;
            let (from, at) = kept[cur];
            ring.push(from);
            let back = angle(at, from);
            let out = leaving.get(&at)?;
            spend(steps, out.len() as u64)?;
            let next = out
                .iter()
                .copied()
                .filter(|&e| !used[e] || e == start)
                .min_by(|&x, &y| {
                    let turn = |e: usize| {
                        let a = (back - angle(at, kept[e].1)).rem_euclid(std::f64::consts::TAU);
                        if a == 0.0 { std::f64::consts::TAU } else { a }
                    };
                    turn(x).total_cmp(&turn(y))
                })?;
            if next == start {
                break;
            }
            cur = next;
        }
        if ring.len() >= 3 {
            loops.push(ring);
        }
    }
    Some(loops)
}

#[cfg(test)]
mod tests {
    use super::split_at_repeats;

    fn k(x: i64) -> (i64, i64) {
        (x, 0)
    }

    #[test]
    fn a_loop_through_one_point_three_times_splits_in_three() {
        // P a b P c d P e f: three loops, each starting where the walk left P.
        let ring = [0, 1, 2, 0, 3, 4, 0, 5, 6].map(k).to_vec();
        let mut loops = split_at_repeats(ring);
        loops.sort();
        assert_eq!(loops, [[0, 1, 2], [0, 3, 4], [0, 5, 6]].map(|l| l.map(k).to_vec()));
    }

    #[test]
    fn a_repeat_at_the_start_and_a_spur_are_handled() {
        // A repeat of the first point splits there; the two-point spur (3 back to 3
        // via 4) is dropped, keeping each loop's order.
        let ring = [0, 1, 2, 0, 3, 4, 3].map(k).to_vec();
        let mut loops = split_at_repeats(ring);
        loops.sort();
        assert_eq!(loops, [[0, 1, 2]].map(|l| l.map(k).to_vec()));
        assert_eq!(split_at_repeats([7, 8, 9].map(k).to_vec()), [[7, 8, 9].map(k).to_vec()]);
    }

    #[test]
    fn the_rest_of_a_split_loop_wraps_round_the_start() {
        // 5 0 1 2 0 6 7: cut at the two 0s, the rest runs 0 6 7 and back round to 5.
        let mut loops = split_at_repeats([5, 0, 1, 2, 0, 6, 7].map(k).to_vec());
        loops.sort();
        assert_eq!(loops, vec![[0, 1, 2].map(k).to_vec(), [0, 6, 7, 5].map(k).to_vec()]);
    }

    #[test]
    fn untangle_stops_when_its_budget_is_short() {
        // A budget one step short of what a bow-tie needs refuses it.
        let bow = vec![(0.0, 0.0), (6.0, 6.0), (6.0, 0.0), (0.0, 6.0)];
        let mut steps = super::MAX_TEXT_STEPS;
        assert!(super::untangle(std::slice::from_ref(&bow), 1e-3, &mut steps).is_some());
        let one = super::MAX_TEXT_STEPS - steps;
        steps = one - 1;
        assert!(super::untangle(&[bow], 1e-3, &mut steps).is_none());
    }
}

