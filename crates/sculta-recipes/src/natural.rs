//! Natural structures built on `noise`: wood cut from a log (`wood`) and woven cloth
//! (`weave`). Same contract as `noise`: coordinates already scaled, `per` = integer period
//! (0 = none) kept exactly, pure and allocation-free.
use crate::noise::{self, h2, hash_u32, u01};

/// `wood()` parameters (see SPEC).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WoodP {
    /// Growth rings per board width.
    pub rings: f32,
    /// 0 flat sawn (cathedral arches), 1 quarter sawn (straight lines), 2 end grain.
    pub cut: u8,
    /// Distance from the pith to the face, in board widths (flat: low = tight arches).
    pub depth: f32,
    /// How much the cut drifts along the board (arch length/count).
    pub taper: f32,
    /// Ring wobble and width irregularity.
    pub irr: f32,
    /// Pores per board width (0 = none); large in early wood (ring-porous: oak, ash).
    pub pores: f32,
    /// Medullary rays per board width (0 = none): short streaks, broad flecks when quarter sawn.
    pub rays: f32,
    /// Chance of a knot per board width of length (0 = none).
    pub knots: f32,
    /// Centre of the early → late wood transition in the ring (0..1).
    pub early: f32,
    /// Pores: 0 large in early wood only (ring-porous: oak, ash), 1 even across the ring
    /// (diffuse-porous: maple, beech, birch).
    pub diffuse: f32,
}

/// `wood()` result. `x` runs along the grain, `y` across; one board per unit of `y` (end
/// grain: per unit cell).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wood {
    /// Ring coordinate (years from the pith): `hash(floor(t))` varies per ring and is
    /// seamless; tiled, `t` wraps by whole rings so it is periodic too.
    pub t: f32,
    /// Position in the ring, 0 = early wood (light, porous) → 1 = late wood (dense, dark).
    pub ring: f32,
    /// Pore mask 0..1.
    pub pore: f32,
    /// Ray mask 0..1.
    pub ray: f32,
    /// Random id 0..1 per board.
    pub board: f32,
    /// Distance to the board's joint (board widths).
    pub edge: f32,
    /// Knot mask 0..1 (dark, dense wood; the rings swirl around it).
    pub knot: f32,
}

/// Scale `s` adjusted so that `per * s` is an integer (periodic sub-lattice).
fn per_scale(per: i32, s: f32) -> (i32, f32) {
    if per > 0 {
        let q = ((per as f32 * s).round() as i32).max(1);
        (q, q as f32 / per as f32)
    } else {
        (0, s)
    }
}

/// Pore/ray-like mask: elongated cells (length `long` along x, `1/across` wide), radius `rad`
/// of a cell. `qy` is any across coordinate (non periodic).
fn streaks(x: f32, qy: f32, per: i32, along: f32, rad: f32, seed: u32) -> f32 {
    let (px, sx) = per_scale(per, along);
    let v = noise::voronoi(x * sx, qy, [px, 0], seed, 1.0);
    1.0 - smooth(rad * 0.55, rad, v.f1)
}

use crate::util::smoothstep as smooth;

/// Wood figure as cut from a log: rings (cylinders around the pith, wobbling), early/late
/// wood phase, pores following the rings, medullary rays. Boards are glued side by side
/// along `y` (one per unit), each from its own log position.
pub fn wood(x: f32, y: f32, per: [i32; 2], seed: u32, p: &WoodP) -> Wood {
    let n = p.rings.max(0.1);
    let end = p.cut >= 2;
    let bx = if end { x.floor() } else { 0.0 };
    let by = y.floor();
    let (fx, fy) = (x - bx, y - by);
    let bi = if end { fold(bx as i32, per[0]) } else { 0 };
    let hb = h2(bi, fold(by as i32, per[1]), seed);
    let (u1, u2, u3) = (
        u01(hb),
        u01(hash_u32(hb ^ 0x51ED)),
        u01(hash_u32(hb ^ 0xB0A7)),
    );
    let s2 = hash_u32(hb ^ 0x2C1B);
    let u4 = u01(hash_u32(hb ^ 0x7E57));
    // slow drift of the cut along the board (periodic in x) and ring wobble
    let (dpx, dsx) = per_scale(per[0], 0.15);
    let drift = noise::fbm(x * dsx, u3 * 64.0, [dpx, 0], s2, 2, 0.35, 2.0) - 0.5;
    let (wpx, wsx) = per_scale(per[0], 0.6);
    let wob = noise::fbm(x * wsx, fy * 2.0 + u2 * 50.0, [wpx, 0], s2 ^ 7, 4, 0.5, 2.0) - 0.5;
    // low-frequency, anisotropic sway of the whole figure (reaction wood, sweep of the log)
    let (spx, ssx) = per_scale(per[0], 0.35);
    let sway = noise::fbm(
        x * ssx,
        fy * 0.8 + u4 * 37.0,
        [spx, 0],
        s2 ^ 11,
        3,
        0.5,
        2.0,
    ) - 0.5;
    // occasional knots: the rings swirl around them
    let (knot, swirl) = knots(x, fy, per[0], hb, p);
    // each board has its own distance to the pith: near it, tight arches; far, long flat lines
    let depth = p.depth * (0.35 + 1.3 * u2);
    let r = match p.cut {
        0 => {
            let y0 = 0.2 + 0.6 * u1 + 0.6 * drift + 0.5 * p.irr * sway;
            (fy - y0).hypot(depth)
        }
        1 => fy + 3.0 * u1 + p.taper * drift + 0.6 * p.irr * sway,
        _ => {
            let c = (0.5 + 0.3 * (u1 - 0.5), 0.5 - p.depth * (1.0 + 0.5 * u2));
            (fx - c.0).hypot(fy - c.1)
        }
    } + p.irr * 1.6 * wob / n;
    // annual growth varies: slow trends over decades plus year-to-year changes (ring widths
    // 0.5x..2x), a function of the radius so every ring keeps its own width along the board
    let mut t = noise::irregular(r * n, p.irr, s2) + swirl;
    if p.cut == 0 {
        // the log tapers: along x the face cuts ever younger rings, which cross the pith line
        // in nested pointed arches (cathedrals). The ramp gains a whole number of units per
        // period, so a whole number `k` of rings per unit keeps the figure periodic; `k`, the
        // pace (warped so arches bunch and stretch) and the direction change per board.
        let k = (p.taper * n * (0.45 + 1.1 * u4)).round();
        let (rpx, rsx) = per_scale(per[0], 0.25);
        let pace = noise::fbm(x * rsx, u1 * 71.0, [rpx, 0], s2 ^ 13, 2, 0.5, 2.0) - 0.5;
        let ramp = x * dsx + 0.6 * drift + 0.35 * pace / rsx.max(1e-3) * dsx + u3;
        let dir = if u1 < 0.5 { 1.0 } else { -1.0 };
        t += k * dir * ramp;
        if dpx > 0 && k > 0.0 {
            // over a period t gains k * dpx whole rings: wrapping by that keeps the ring index
            // (floor(t)) periodic, and its jumps fall on ring boundaries
            t = t.rem_euclid(k * dpx as f32);
        }
    }
    let ring = t - t.floor();
    let e = p.early - 0.25;
    let early = 1.0 - smooth(0.12 + e, 0.38 + e, ring);
    // pore size follows the early wood (ring-porous) or stays even (diffuse-porous)
    let pz = early + p.diffuse * (0.5 - early);
    let pore = if p.pores > 0.0 {
        if end {
            let (pp, s) = per_scale(per[0], p.pores);
            let (pq, t) = per_scale(per[1], p.pores);
            let v = noise::voronoi(x * s, y * t, [pp, pq], seed ^ 0x9A3, 1.0);
            1.0 - smooth(0.1 + 0.2 * pz, 0.18 + 0.25 * pz, v.f1)
        } else {
            streaks(
                x,
                fy * p.pores + u1 * 53.0,
                per[0],
                p.pores / 14.0,
                0.14 + 0.26 * pz,
                seed ^ 0x9A3,
            )
        }
    } else {
        0.0
    };
    let ray = if p.rays > 0.0 && !end {
        let (along, rad) = if p.cut == 1 {
            (0.35, 0.42)
        } else {
            (0.16, 0.2)
        };
        let q = noise::fbm(
            x * 4.0,
            fy * 8.0 + u3 * 31.0,
            [per[0] * 4, 0],
            seed ^ 0x77,
            3,
            0.5,
            2.0,
        );
        streaks(
            x,
            fy * p.rays + u2 * 97.0,
            per[0],
            p.rays * along / 8.0,
            rad * (0.6 + 0.8 * q),
            seed ^ 0x3F1,
        )
    } else {
        0.0
    };
    let edge = if end {
        fx.min(1.0 - fx).min(fy).min(1.0 - fy)
    } else {
        fy.min(1.0 - fy)
    };
    Wood {
        t,
        ring,
        pore: pore * (1.0 - knot),
        ray: ray * (1.0 - knot),
        board: u01(hash_u32(hb ^ 0x68E3_1DA4)),
        edge,
        knot,
    }
}

/// Knots of a board (`p.knots` = chance per board width of length): (mask 0..1, ring shift
/// that makes the rings swirl around it). Periodic in x with `per`.
fn knots(x: f32, fy: f32, per: i32, hb: u32, p: &WoodP) -> (f32, f32) {
    if p.knots <= 0.0 || p.cut >= 2 {
        return (0.0, 0.0);
    }
    let (kp, ks) = per_scale(per, 1.0);
    let (mut mask, mut swirl) = (0.0f32, 0.0f32);
    for (i, h) in noise::sparse_cells(x * ks, kp, hb, p.knots) {
        let xc = (i as f32 + 0.15 + 0.7 * u01(hash_u32(h ^ 1))) / ks;
        let yc = 0.15 + 0.7 * u01(hash_u32(h ^ 2));
        let rk = 0.035 + 0.07 * u01(hash_u32(h ^ 3));
        // knots are a little longer along the grain
        let d = ((x - xc) / 1.6).hypot(fy - yc);
        mask = mask.max(1.0 - smooth(0.75 * rk, rk, d));
        swirl += p.rings * rk * 1.8 * (-(d / (3.0 * rk)).powi(2)).exp();
    }
    (mask, swirl)
}

/// `weave()` parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaveP {
    /// 0 plain (toile), 1 twill (sergé `a` over `b` under), 2 satin (`a`-end, step `b`).
    pub pat: u8,
    pub a: i32,
    pub b: i32,
    /// Yarn width / pitch (0..1; < 1 shows gaps).
    pub w: f32,
    /// Slubs: yarn thickness irregularity.
    pub irr: f32,
}

/// `weave()` result; one yarn per unit: warp yarns run along `y` (columns), weft along `x`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weave {
    /// Height 0..1 (yarn crowns 1, holes 0).
    pub h: f32,
    /// 1 where the warp is on top, 0 weft.
    pub warp: f32,
    /// Random id 0..1 of the visible yarn.
    pub id: f32,
    /// Fibres along the visible yarn 0..1 (mean 0.5).
    pub fiber: f32,
    /// 1 in the holes between yarns.
    pub gap: f32,
}

/// Warp over weft at cell (i, j)?
fn warp_up(p: &WeaveP, i: i32, j: i32) -> bool {
    match p.pat {
        0 => (i + j).rem_euclid(2) == 0,
        1 => (i + j).rem_euclid(p.a + p.b) < p.a,
        _ => (i * p.b - j).rem_euclid(p.a) == 0,
    }
}

/// Repeat (cells) of the pattern on each axis.
pub fn weave_repeat(p: &WeaveP) -> i32 {
    match p.pat {
        0 => 2,
        1 => p.a + p.b,
        _ => p.a,
    }
}

/// Woven cloth: each yarn has a round section and dives under the crossing yarn where the
/// other one is on top (crimp).
pub fn weave(x: f32, y: f32, per: [i32; 2], seed: u32, p: &WeaveP) -> Weave {
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - i as f32, y - j as f32);
    let (fi, fj) = (fold(i, per[0]), fold(j, per[1]));
    let up = |di: i32, dj: i32| -> f32 {
        f32::from(u8::from(warp_up(
            p,
            fold(i + di, per[0]),
            fold(j + dj, per[1]),
        )))
    };
    // crimp: level of a yarn at this point (1 over, 0 under), cosine blend to the neighbour
    let blend = |c: f32, prev: f32, next: f32, f: f32| -> f32 {
        let (o, t) = if f < 0.5 {
            (prev, 0.5 - f)
        } else {
            (next, f - 0.5)
        };
        let k = 0.5 - 0.5 * (std::f32::consts::PI * t).cos(); // 0 at centre, 1 at border
        c + (0.5 * (c + o) - c) * k
    };
    let c = up(0, 0);
    let zw = blend(c, up(0, -1), up(0, 1), fy);
    let zf = 1.0 - blend(c, up(-1, 0), up(1, 0), fx);
    let hw = hash_u32((fi as u32).wrapping_mul(0x9E37_79B1) ^ seed);
    let hf = hash_u32((fj as u32).wrapping_mul(0x85EB_CA6B) ^ seed ^ 0x5bd1);
    let slub = |h: u32, t: f32, pp: i32| -> f32 {
        let (q, s) = per_scale(pp, 0.7);
        1.0 + p.irr * 0.8 * (noise::value(t * s, u01(h) * 61.0, [q, 0], h) - 0.5)
    };
    let prof = |d: f32, w: f32| -> f32 {
        let e = (2.0 * d / w.max(1e-3)).abs();
        (1.0 - e * e).max(0.0).sqrt()
    };
    let ww = p.w * slub(hw, y, per[1]);
    let wf = p.w * slub(hf, x, per[0]);
    let sw = prof(fx - 0.5, ww);
    let sf = prof(fy - 0.5, wf);
    let hwv = if sw > 0.0 {
        (0.35 + 0.65 * zw) * (0.4 + 0.6 * sw)
    } else {
        0.0
    };
    let hfv = if sf > 0.0 {
        (0.35 + 0.65 * zf) * (0.4 + 0.6 * sf)
    } else {
        0.0
    };
    let warp = hwv >= hfv && hwv > 0.0;
    let (h, idh) = if warp { (hwv, hw) } else { (hfv, hf) };
    let fiber = if warp {
        let (q, s) = per_scale(per[0], 23.0);
        let (r, t) = per_scale(per[1], 2.0);
        noise::value(x * s, y * t, [q, r], seed ^ 0xF1)
    } else {
        let (q, s) = per_scale(per[0], 2.0);
        let (r, t) = per_scale(per[1], 23.0);
        noise::value(x * s, y * t, [q, r], seed ^ 0xF2)
    };
    Weave {
        h,
        warp: f32::from(u8::from(warp)),
        id: u01(hash_u32(idh ^ 0x68E3)),
        fiber,
        gap: f32::from(u8::from(hwv == 0.0 && hfv == 0.0)),
    }
}

fn fold(i: i32, per: i32) -> i32 {
    if per > 0 {
        i.rem_euclid(per)
    } else {
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WP: WoodP = WoodP {
        rings: 12.0,
        cut: 0,
        depth: 0.6,
        taper: 0.3,
        irr: 0.5,
        pores: 40.0,
        rays: 20.0,
        knots: 0.0,
        early: 0.25,
        diffuse: 0.0,
    };

    #[test]
    fn wood_is_periodic_bounded_and_seeded() {
        let per = [3, 2];
        for cut in 0..3 {
            let p = WoodP { cut, ..WP };
            for k in 0..200 {
                let (x, y) = (k as f32 * 0.137 % 3.0, k as f32 * 0.071 % 2.0);
                let a = wood(x, y, per, 5, &p);
                let b = wood(x + 3.0, y - 2.0, per, 5, &p);
                // t may wrap by whole rings (see `Wood::t`)
                let dt = a.t - b.t;
                assert!(
                    (dt - dt.round()).abs() < 1e-3,
                    "cut {cut} t {} {}",
                    a.t,
                    b.t
                );
                assert!((a.pore - b.pore).abs() < 1e-3 && (a.ray - b.ray).abs() < 1e-3);
                for v in [a.ring, a.pore, a.ray, a.board] {
                    assert!((0.0..=1.0).contains(&v), "{a:?}");
                }
                assert!(a.edge >= 0.0 && a.edge <= 0.5);
                assert_eq!(a, wood(x, y, per, 5, &p));
            }
        }
        assert_ne!(wood(0.3, 0.4, per, 1, &WP), wood(0.3, 0.4, per, 2, &WP));
    }

    #[test]
    fn wood_rings_follow_the_cut() {
        // quarter sawn: rings change across (y), barely along (x); flat: arches (t min at the
        // pith line inside the board); early wood is porous
        let q = WoodP {
            cut: 1,
            irr: 0.0,
            taper: 0.0,
            ..WP
        };
        let d = |p: &WoodP, a: (f32, f32), b: (f32, f32)| {
            (wood(a.0, a.1, [0, 0], 3, p).t - wood(b.0, b.1, [0, 0], 3, p).t).abs()
        };
        assert!(d(&q, (0.2, 0.3), (0.2, 0.6)) > 3.0);
        assert!(d(&q, (0.2, 0.3), (0.9, 0.3)) < 0.01);
        let mut early = (0.0, 0);
        let mut late = (0.0, 0);
        for k in 0..4000 {
            let w = wood(k as f32 * 0.0137, (k as f32 * 0.0071) % 1.0, [0, 0], 9, &WP);
            if w.ring < 0.15 {
                early = (early.0 + w.pore, early.1 + 1);
            } else if w.ring > 0.6 {
                late = (late.0 + w.pore, late.1 + 1);
            }
        }
        assert!(early.0 / early.1 as f32 > 2.0 * late.0 / late.1 as f32);
        // diffuse-porous: pores as large in late wood as in early wood
        let dp = WoodP { diffuse: 1.0, ..WP };
        let (mut e, mut l) = ((0.0, 0), (0.0, 0));
        for k in 0..4000 {
            let w = wood(k as f32 * 0.0137, (k as f32 * 0.0071) % 1.0, [0, 0], 9, &dp);
            if w.ring < 0.15 {
                e = (e.0 + w.pore, e.1 + 1);
            } else if w.ring > 0.6 {
                l = (l.0 + w.pore, l.1 + 1);
            }
        }
        let r = (e.0 / e.1 as f32) / (l.0 / l.1 as f32);
        assert!(r > 0.6 && r < 1.6, "early/late pores {r}");
    }

    #[test]
    fn wood_knots_are_occasional_and_periodic() {
        let p = WoodP { knots: 0.4, ..WP };
        let (mut hit, mut n) = (0, 0);
        for k in 0..20000 {
            let (x, y) = (k as f32 * 0.0137 % 4.0, k as f32 * 0.0071 % 2.0);
            let a = wood(x, y, [4, 2], 3, &p);
            assert!((a.knot - wood(x + 4.0, y, [4, 2], 3, &p).knot).abs() < 1e-4);
            hit += (a.knot > 0.5) as i32;
            n += 1;
        }
        let f = hit as f32 / n as f32;
        assert!(f > 0.001 && f < 0.1, "knot area {f}");
        assert_eq!(wood(0.3, 0.4, [4, 2], 3, &WP).knot, 0.0);
    }

    #[test]
    fn wood_cathedrals_keep_rings_continuous() {
        // the taper ramp wraps by whole rings: along a board the ring phase never jumps
        // and the ring index floor(t) only changes where a ring boundary is crossed, also
        // across the tile wrap (x = 4 back to 0)
        let p = WoodP { taper: 0.5, ..WP };
        for y in [0.3, 0.5, 1.7] {
            let mut prev = wood(0.0, y, [4, 2], 4, &p);
            for k in 1..=4000 {
                let x = k as f32 * 0.001;
                let w = wood(x, y, [4, 2], 4, &p);
                let d = (w.ring - prev.ring).abs();
                assert!(
                    d.min(1.0 - d) < 0.25,
                    "jump {} -> {} at x {x}",
                    prev.ring,
                    w.ring
                );
                if d < 0.5 {
                    assert_eq!(w.t.floor(), prev.t.floor(), "ring index jump at x {x}");
                }
                prev = w;
            }
            let w0 = wood(0.0, y, [4, 2], 4, &p);
            assert_eq!(prev.t.floor(), w0.t.floor(), "seam at the tile wrap");
        }
    }

    #[test]
    fn weave_patterns() {
        let plain = WeaveP {
            pat: 0,
            a: 2,
            b: 1,
            w: 0.9,
            irr: 0.0,
        };
        let top = |p: &WeaveP, i: i32, j: i32| weave(i as f32 + 0.5, j as f32 + 0.5, [0, 0], 1, p);
        // plain: checkerboard; twill 2/1: diagonal; satin 5/2: one warp float per row
        assert_eq!(top(&plain, 0, 0).warp, 1.0);
        assert_eq!(top(&plain, 1, 0).warp, 0.0);
        let tw = WeaveP { pat: 1, ..plain };
        for i in 0..6 {
            assert_eq!(top(&tw, i, 0).warp, top(&tw, i + 1, -1).warp);
        }
        let sat = WeaveP {
            pat: 2,
            a: 5,
            b: 2,
            ..plain
        };
        for j in 0..5 {
            let n: f32 = (0..5).map(|i| top(&sat, i, j).warp).sum();
            assert_eq!(n, 1.0);
        }
        // crowns high, holes between yarns at 0, periodic, bounded
        let gappy = WeaveP {
            w: 0.7,
            irr: 0.5,
            ..plain
        };
        assert!(top(&plain, 0, 0).h > 0.9);
        assert_eq!(weave(0.02, 0.02, [0, 0], 1, &gappy).gap, 1.0);
        for k in 0..300 {
            let (x, y) = (k as f32 * 0.113 % 4.0, k as f32 * 0.057 % 6.0);
            let a = weave(x, y, [4, 6], 2, &gappy);
            let b = weave(x - 4.0, y + 6.0, [4, 6], 2, &gappy);
            assert!(
                (a.h - b.h).abs() < 1e-4 && (a.fiber - b.fiber).abs() < 1e-4,
                "{a:?} {b:?}"
            );
            assert!((0.0..=1.0).contains(&a.h) && (0.0..=1.0).contains(&a.fiber));
        }
    }
}
