//! Resolves glyph contours that cross themselves or each other, or touch along part
//! of an edge, into simple loops that do not overlap, under the non-zero fill rule
//! fonts use: the boundary between filled and empty, with the filled side on the left
//! (outlines counter-clockwise, holes clockwise).

use std::collections::{HashMap, HashSet};

type Pt = (f64, f64);
type Key = (i64, i64);
/// For each edge, the points where it is cut, with their fraction along it.
type Cuts = Vec<Vec<(f64, Pt)>>;

// Pair tests, distance tests, winding samples and trace steps for one glyph. A tangled
// real glyph needs a few million; past this the glyph keeps its contours as they are.
const MAX_STEPS: u64 = 50_000_000;

/// The non-zero boundary of `contours` as simple loops, or `None` when no two edges
/// cross, overlap or touch mid-edge (the contours are then left as they are), or when
/// the glyph is too tangled for the work budget. `eps` is the distance under which
/// two points are one; points are snapped to a grid of that size.
pub(crate) fn untangle(contours: &[Vec<Pt>], eps: f64) -> Option<Vec<Vec<Pt>>> {
    let edges: Vec<(Pt, Pt)> = contours
        .iter()
        .flat_map(|c| (0..c.len()).map(move |i| (c[i], c[(i + 1) % c.len()])))
        .filter(|(a, b)| a != b)
        .collect();
    let mut steps = 0u64;
    let cuts = find_cuts(&edges, eps, &mut steps)?;
    let snap = |p: Pt| -> Key { ((p.0 / eps).round() as i64, (p.1 / eps).round() as i64) };
    let point = |k: Key| -> Pt { (k.0 as f64 * eps, k.1 as f64 * eps) };

    // Each edge, split at its cuts, as pieces between snapped points.
    let mut pieces: Vec<(Key, Key)> = Vec::new();
    for (&(a, b), mut c) in edges.iter().zip(cuts) {
        c.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut prev = snap(a);
        for k in c.into_iter().map(|(_, p)| snap(p)).chain([snap(b)]) {
            if k != prev {
                pieces.push((prev, k));
                prev = k;
            }
        }
    }

    // Keep a piece where filled meets empty, turned so the filled side is on its left.
    let mut kept: Vec<(Key, Key)> = Vec::new();
    let mut seen: HashSet<(Key, Key)> = HashSet::new();
    for (i, &(ka, kb)) in pieces.iter().enumerate() {
        let (a, b) = (point(ka), point(kb));
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let m = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
        // Sample no farther out than half the way to any other piece, so the sample
        // stays in the face beside this one.
        let mut room = 0.25 * len;
        for (j, &(kc, kd)) in pieces.iter().enumerate() {
            steps += 1;
            if j == i || (kc, kd) == (ka, kb) || (kc, kd) == (kb, ka) {
                continue;
            }
            room = room.min(0.5 * dist_to_seg(m, point(kc), point(kd)));
        }
        if steps > MAX_STEPS || room <= 0.0 {
            return None;
        }
        let n = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
        steps += 2 * edges.len() as u64;
        let left = winding(&edges, (m.0 + room * n.0, m.1 + room * n.1)) != 0;
        let right = winding(&edges, (m.0 - room * n.0, m.1 - room * n.1)) != 0;
        let piece = match (left, right) {
            (true, false) => (ka, kb),
            (false, true) => (kb, ka),
            _ => continue,
        };
        if seen.insert(piece) {
            kept.push(piece);
        }
    }

    let loops = trace_loops(&kept, &mut steps)?;
    Some(
        loops
            .into_iter()
            .map(|l| l.into_iter().map(point).collect())
            .collect(),
    )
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
    order.sort_by(|&i, &j| x_lo(i).total_cmp(&x_lo(j)));
    let mut cuts: Cuts = vec![Vec::new(); n];
    // Real glyphs cross a handful of times; a crafted one could cross n^2 / 2 times.
    let max_cuts = 4 * n + 1_000;
    let mut found = 0usize;
    for (oi, &i) in order.iter().enumerate() {
        for &j in &order[oi + 1..] {
            if x_lo(j) > x_hi(i) + eps {
                break;
            }
            *steps += 1;
            if *steps > MAX_STEPS || found > max_cuts {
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

/// Joins directed pieces into closed loops. Where several leave one point (shapes
/// touching there), each loop takes the first clockwise from the way it came in, so
/// it keeps to one face and the loops stay simple. `None` if a loop cannot close.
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
            let next = leaving
                .get(&at)?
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
            *steps += 1;
            if *steps > MAX_STEPS {
                return None;
            }
            if next == start {
                break;
            }
            if used[next] {
                return None;
            }
            cur = next;
        }
        if ring.len() >= 3 {
            loops.push(ring);
        }
    }
    Some(loops)
}
