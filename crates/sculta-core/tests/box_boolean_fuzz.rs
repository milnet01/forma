//! #190: seeded fuzz of axis-aligned box booleans against an exact cell-decomposition oracle.
//!
//! 800 random sequences of 2-6 boxes combined with add/cut/intersect. Box corners sit on a 0.5
//! grid (600 cases) or a 0.37 grid (200 cases), so faces often touch or lie in the same plane.
//! The exact volume of each sequence is computed by splitting space along every box coordinate
//! and evaluating the CSG expression at each cell centre (integer arithmetic, so exact).
//!
//! A case passes when every boolean succeeds and either
//! - the exact result is empty and the kernel returns an empty mesh, or
//! - the result is a valid solid by the kernel's own invariants (watertight, consistent winding,
//!   no non-manifold edges or vertices, no overlapping or self-intersecting shells) and its
//!   volume matches the exact value to `VOL_REL_TOL` relative.
//!
//! The full 800 cases run in release builds; debug builds run the first `DEBUG_CASES` of them.

use sculta_core::boolean::{boolean_op, check_overlapping_components, check_self_intersections, BoolOp, OverlapCheck};
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::mesh::PolyMesh;
use sculta_core::primitives::make_box;

/// Relative volume tolerance. Inputs are exact multiples of the grid, so the only legitimate error
/// is f64 round-off in the signed-volume sum (~1e-15 relative); 1e-9 leaves wide headroom while
/// still catching any vertex that moved (the drift reported in #190 was 2e-5..6e-5).
const VOL_REL_TOL: f64 = 1e-9;
/// Cases that must pass out of 800 (release) — see the issue for the 736/800 baseline.
const MIN_PASS_FULL: usize = 800;
const DEBUG_CASES: usize = 120;

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        // splitmix64: deterministic, no external crate.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as u64) as i64
    }
}

/// A box in integer grid units: `[lo, hi)` per axis.
#[derive(Clone, Copy, Debug)]
struct IBox {
    lo: [i64; 3],
    hi: [i64; 3],
}

#[derive(Clone, Debug)]
struct Case {
    grid: f64,
    first: IBox,
    steps: Vec<(BoolOp, IBox)>,
}

fn random_box(rng: &mut Rng) -> IBox {
    let mut lo = [0; 3];
    let mut hi = [0; 3];
    for k in 0..3 {
        let size = rng.range(1, 5);
        lo[k] = rng.range(0, 10 - size);
        hi[k] = lo[k] + size;
    }
    IBox { lo, hi }
}

const SEED: u64 = 0x5eed_0190;

fn gen_cases(seed: u64) -> Vec<Case> {
    let mut rng = Rng(seed);
    let mut cases = Vec::with_capacity(800);
    for i in 0..800 {
        let grid = if i < 600 { 0.5 } else { 0.37 };
        let n = rng.range(2, 6) as usize;
        let first = random_box(&mut rng);
        let steps = (1..n)
            .map(|_| {
                // add 45%, cut 35%, intersect 20%: an even split makes over a third of the
                // sequences trivially empty (an early intersect of disjoint boxes).
                let op = match rng.below(20) {
                    0..=8 => BoolOp::Union,
                    9..=15 => BoolOp::Difference,
                    _ => BoolOp::Intersect,
                };
                (op, random_box(&mut rng))
            })
            .collect();
        cases.push(Case { grid, first, steps });
    }
    cases
}

/// Exact volume in grid cells (multiply by grid^3 for world volume).
fn exact_cells(c: &Case) -> i64 {
    let mut coords: [Vec<i64>; 3] = Default::default();
    for b in std::iter::once(&c.first).chain(c.steps.iter().map(|(_, b)| b)) {
        for (k, axis) in coords.iter_mut().enumerate() {
            axis.push(b.lo[k]);
            axis.push(b.hi[k]);
        }
    }
    for v in &mut coords {
        v.sort_unstable();
        v.dedup();
    }
    // Cell centres in doubled coordinates stay integral.
    let inside = |b: &IBox, p: [i64; 3]| (0..3).all(|k| 2 * b.lo[k] < p[k] && p[k] < 2 * b.hi[k]);
    let mut cells = 0i64;
    for x in coords[0].windows(2) {
        for y in coords[1].windows(2) {
            for z in coords[2].windows(2) {
                let p = [x[0] + x[1], y[0] + y[1], z[0] + z[1]];
                let mut s = inside(&c.first, p);
                for (op, b) in &c.steps {
                    let t = inside(b, p);
                    s = match op {
                        BoolOp::Union => s || t,
                        BoolOp::Difference => s && !t,
                        BoolOp::Intersect => s && t,
                    };
                }
                if s {
                    cells += (x[1] - x[0]) * (y[1] - y[0]) * (z[1] - z[0]);
                }
            }
        }
    }
    cells
}

fn box_mesh(b: &IBox, g: f64) -> PolyMesh {
    let size = |k: usize| (b.hi[k] - b.lo[k]) as f64 * g;
    let ctr = |k: usize| (b.lo[k] + b.hi[k]) as f64 * g * 0.5;
    let mut m = make_box(size(0), size(1), size(2), 1);
    m.translate(Vec3::new(ctr(0), ctr(1), ctr(2)));
    m
}

/// Sculta-Pipe source for a case, for pasting a failure into `sculta eval --strict`.
fn script(c: &Case) -> String {
    let g = c.grid;
    let fmt_box = |b: &IBox| {
        let s: Vec<String> = (0..3).map(|k| format!("{}", (b.hi[k] - b.lo[k]) as f64 * g)).collect();
        let a: Vec<String> = (0..3).map(|k| format!("{}", (b.lo[k] + b.hi[k]) as f64 * g * 0.5)).collect();
        (s.join(","), a.join(","))
    };
    let (s, a) = fmt_box(&c.first);
    let mut out = format!("p = box({s}) | move({a})");
    for (op, b) in &c.steps {
        let (s, a) = fmt_box(b);
        let name = match op {
            BoolOp::Union => "add",
            BoolOp::Difference => "cut",
            BoolOp::Intersect => "intersect",
        };
        out.push_str(&format!("\n  | {name}(box({s}), at=({a}))"));
    }
    out
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Outcome {
    Pass,
    Rejected,
    Invalid,
    VolumeDrift,
    NotEmpty,
}

fn run_case(c: &Case) -> (Outcome, String) {
    let mut acc = box_mesh(&c.first, c.grid);
    for (i, (op, b)) in c.steps.iter().enumerate() {
        match boolean_op(&acc, &box_mesh(b, c.grid), *op, None, 2 + i as u32) {
            Ok(m) => acc = m,
            Err(e) => return (Outcome::Rejected, format!("step {}: {e}", i + 1)),
        }
    }
    let exact = exact_cells(c) as f64 * c.grid.powi(3);
    if exact == 0.0 {
        return if acc.faces.is_empty() {
            (Outcome::Pass, String::new())
        } else {
            (Outcome::NotEmpty, format!("expected empty, got vol={:.6e} F={}", acc.signed_volume(), acc.faces.len()))
        };
    }
    let inv = MeshInvariants::compute(&acc);
    let topo_ok = inv.watertight
        && inv.consistent_winding
        && inv.non_manifold_edges == 0
        && inv.non_manifold_verts == 0
        && inv.nan_verts == 0
        && !acc.faces.is_empty()
        && !inv.has_negligible_volume();
    if !topo_ok {
        return (
            Outcome::Invalid,
            format!(
                "WT={} CW={} NM={} NMV={} B={} F={} vol={:.9} exact={exact}",
                inv.watertight,
                inv.consistent_winding,
                inv.non_manifold_edges,
                inv.non_manifold_verts,
                inv.boundary_edges,
                acc.faces.len(),
                inv.signed_volume
            ),
        );
    }
    if inv.components > 1 && check_overlapping_components(&acc) != OverlapCheck::Clear {
        return (Outcome::Invalid, format!("{} shells overlap", inv.components));
    }
    if check_self_intersections(&acc, sculta_core::boolean::SELF_INTERSECTION_BUDGET) != OverlapCheck::Clear {
        return (Outcome::Invalid, "self-intersecting".to_string());
    }
    let rel = (inv.signed_volume - exact).abs() / exact;
    if rel > VOL_REL_TOL {
        return (Outcome::VolumeDrift, format!("vol={:.12} exact={exact} rel={rel:.2e}", inv.signed_volume));
    }
    (Outcome::Pass, String::new())
}

#[test]
fn issue_190_box_boolean_fuzz() {
    // `BOX_FUZZ_SEED=<n>` explores other case sets; the floor only applies to the default seed.
    let seed = std::env::var("BOX_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(SEED);
    let cases = gen_cases(seed);
    let n = if cfg!(debug_assertions) { DEBUG_CASES } else { cases.len() };
    let t0 = std::time::Instant::now();
    let mut counts = [0usize; 5];
    let mut failures = Vec::new();
    let mut empty = 0usize;
    for (i, c) in cases.iter().take(n).enumerate() {
        empty += usize::from(exact_cells(c) == 0);
        let (o, msg) = run_case(c);
        counts[o as usize] += 1;
        if o != Outcome::Pass {
            failures.push(format!("case {i} (grid {}): {o:?}: {msg}\n{}", c.grid, script(c)));
        }
    }
    let pass = counts[Outcome::Pass as usize];
    println!(
        "box fuzz: {pass}/{n} pass (rejected={} invalid={} volume_drift={} not_empty={}; {empty} exactly empty) in {:.2?}",
        counts[Outcome::Rejected as usize],
        counts[Outcome::Invalid as usize],
        counts[Outcome::VolumeDrift as usize],
        counts[Outcome::NotEmpty as usize],
        t0.elapsed()
    );
    for f in failures.iter().take(if std::env::var_os("BOX_FUZZ_ALL").is_some() { usize::MAX } else { 12 }) {
        println!("{f}\n");
    }
    if seed != SEED {
        return;
    }
    let floor = if n == cases.len() { MIN_PASS_FULL } else { n * MIN_PASS_FULL / cases.len() };
    assert!(pass >= floor, "box fuzz: {pass}/{n} pass, below the floor of {floor}");
}

/// The smallest failing input from #190: a three-box union rejected as non-manifold.
#[test]
fn issue_190_three_box_union() {
    let c = Case {
        grid: 0.5,
        first: IBox { lo: [6, 1, 4], hi: [9, 5, 8] },
        steps: vec![
            (BoolOp::Union, IBox { lo: [4, 5, 1], hi: [6, 9, 4] }),
            (BoolOp::Union, IBox { lo: [3, 1, 2], hi: [7, 3, 6] }),
        ],
    };
    assert_eq!(exact_cells(&c) as f64 * 0.125, 12.5);
    let (o, msg) = run_case(&c);
    assert_eq!(o, Outcome::Pass, "{msg}");
}

/// Two unit boxes touching along one edge: #190 reported volume 2.0000483 and a shifted bbox.
#[test]
fn issue_190_edge_touching_union_is_exact() {
    let c = Case {
        grid: 0.5,
        first: IBox { lo: [-1, -1, -1], hi: [1, 1, 1] },
        steps: vec![(BoolOp::Union, IBox { lo: [1, 1, -1], hi: [3, 3, 1] })],
    };
    let (o, msg) = run_case(&c);
    assert_eq!(o, Outcome::Pass, "{msg}");
}

/// An intersect whose operands only touch, followed by a cut: the exact result is empty, but the
/// perturbation retry used to leave a 7e-5 sliver behind (the "exactly empty" row of #190).
#[test]
fn issue_190_touching_intersect_stays_empty() {
    let c = Case {
        grid: 0.5,
        first: IBox { lo: [7, 5, 6], hi: [9, 6, 10] },
        steps: vec![
            (BoolOp::Union, IBox { lo: [1, 0, 5], hi: [6, 5, 9] }),
            (BoolOp::Union, IBox { lo: [6, 5, 3], hi: [9, 7, 7] }),
            (BoolOp::Intersect, IBox { lo: [6, 4, 4], hi: [10, 5, 9] }),
            (BoolOp::Difference, IBox { lo: [3, 2, 3], hi: [4, 5, 8] }),
        ],
    };
    assert_eq!(exact_cells(&c), 0);
    let (o, msg) = run_case(&c);
    assert_eq!(o, Outcome::Pass, "{msg}");
}

/// Two boxes cut so that the remaining solid meets itself along an edge whose ends are joined
/// through other faces: the edge has to be split across the empty wedges, not the solid ones.
#[test]
fn issue_190_cut_edge_closing_through_both_ends() {
    let c = Case {
        grid: 0.5,
        first: IBox { lo: [2, 5, 1], hi: [7, 8, 4] },
        steps: vec![
            (BoolOp::Union, IBox { lo: [7, 3, 0], hi: [10, 7, 5] }),
            (BoolOp::Difference, IBox { lo: [5, 3, 1], hi: [8, 6, 5] }),
            (BoolOp::Difference, IBox { lo: [8, 6, 1], hi: [10, 9, 4] }),
        ],
    };
    let (o, msg) = run_case(&c);
    assert_eq!(o, Outcome::Pass, "{msg}");
}

#[test]
fn tangent_cut_preserves_the_original_mesh_and_batched_holes() {
    use sculta_core::boolean::boolean_batch;
    let mut part = make_box(2.0, 2.0, 2.0, 1);
    part.translate(Vec3::new(1e-6, 0.0, 0.0));
    let tool = make_box(1.0, 1.0, 1.0, 2);
    let mut hole = tool.clone();
    hole.translate(Vec3::new(-0.25, 0.0, 0.0));
    for center in [
        Vec3::new(1.5, 1.5, 1.5),
        Vec3::new(1.5, 1.5, 0.0),
        Vec3::new(0.0, 1.5, 0.0),
    ] {
        let mut tangent = tool.clone();
        tangent.translate(center);
        let cut = boolean_op(&part, &tangent, BoolOp::Difference, None, 3).unwrap();
        assert_eq!(cut.verts, part.verts);
        assert_eq!(cut.faces.len(), part.faces.len());
        let common = boolean_op(&part, &tangent, BoolOp::Intersect, None, 3).unwrap();
        assert!(common.faces.is_empty());
        let batch = boolean_batch(&part, &[tangent, hole.clone()], BoolOp::Difference, None, 3).unwrap();
        assert!((batch.signed_volume() - 7.0).abs() < 1e-9);
    }
}

#[test]
fn edge_against_face_distinguishes_tangency_from_penetration() {
    use sculta_core::primitives::make_cylinder;
    for (x, expected) in [(2.0, OverlapCheck::Clear), (1.999, OverlapCheck::Overlap)] {
        let mut cylinder = make_cylinder(1.0, 2.0, 64, 1);
        let mut slab = make_box(2.0, 3.0, 3.0, 2);
        slab.translate(Vec3::new(x, 0.0, 0.0));
        cylinder.append_mesh(&slab);
        assert_eq!(check_overlapping_components(&cylinder), expected, "x={x}");
    }
}

/// Seed 80, case 771. The cavity shares an edge with the outside at the
/// re-entrant corner. Its negative shell bounds the same material.
#[test]
fn cavity_touching_a_reentrant_edge_is_not_a_second_solid() {
    let c = Case {
        grid: 0.37,
        first: IBox { lo: [2, 1, 2], hi: [6, 6, 7] },
        steps: vec![
            (BoolOp::Union, IBox { lo: [5, 0, 1], hi: [9, 4, 5] }),
            (BoolOp::Union, IBox { lo: [3, 2, 5], hi: [7, 5, 9] }),
            (BoolOp::Difference, IBox { lo: [4, 2, 3], hi: [6, 3, 6] }),
        ],
    };
    let (outcome, msg) = run_case(&c);
    assert_eq!(outcome, Outcome::Pass, "{msg}");
}

#[test]
fn cavity_crossing_the_outer_wall_still_reports_overlap() {
    let mut outer = make_box(2.0, 2.0, 2.0, 1);
    let mut cavity = make_box(1.0, 1.0, 1.0, 2);
    cavity.flip_winding();
    cavity.translate(Vec3::new(0.51, 0.0, 0.0));
    outer.append_mesh(&cavity);
    assert_eq!(check_overlapping_components(&outer), OverlapCheck::Overlap);
}
