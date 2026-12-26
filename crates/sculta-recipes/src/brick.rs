//! Registry of the pattern builtins ("bricks"): each takes a coordinate, constant named
//! parameters and a seed, and returns a record whose fields are read with `.name`.
//!
//! Adding a pattern = one [`Brick`] entry in [`BRICKS`]: the compiler, the field access,
//! the evaluator, the error messages and the function lists all read this table.

use crate::eval::{Coord, Lin};
use crate::natural::{self, WeaveP, WoodP};
use crate::noise::{self, BrkP};

/// A constant named parameter: default, clamp range, rounded to an integer or not.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    /// 1 scalar, 2 vec2 (named only; a float sets both components).
    pub w: u8,
    pub def: f32,
    pub lo: f32,
    pub hi: f32,
    pub int: bool,
}

const fn p(name: &'static str, def: f32) -> Param {
    Param {
        name,
        w: 1,
        def,
        lo: f32::NEG_INFINITY,
        hi: f32::INFINITY,
        int: false,
    }
}
const fn r(name: &'static str, def: f32, lo: f32, hi: f32) -> Param {
    Param {
        name,
        w: 1,
        def,
        lo,
        hi,
        int: false,
    }
}
const fn i(name: &'static str, def: f32, lo: f32, hi: f32) -> Param {
    Param {
        name,
        w: 1,
        def,
        lo,
        hi,
        int: true,
    }
}

const fn v2(name: &'static str, def: f32, lo: f32, hi: f32) -> Param {
    Param {
        name,
        w: 2,
        def,
        lo,
        hi,
        int: false,
    }
}

impl Param {
    /// Value as the pattern sees it.
    pub fn apply(&self, v: f32) -> f32 {
        let v = if self.int { v.round() } else { v };
        v.clamp(self.lo, self.hi)
    }
}

/// Compile-time adjustment of a call (after the coordinate is built, before the seed).
pub struct Prep<'a> {
    /// Parameter values (already clamped), in [`Brick::params`] order.
    pub k: &'a mut [f32],
    pub c: &'a mut Coord,
    /// Scale of the coordinate relative to uv.
    pub l: &'a Lin,
    /// Linear info of the record (`.local` reads row 2); zero by default.
    pub out: Lin,
    pub tile: bool,
    /// Per coordinate component: it must repeat (it varies along an axis that tiles).
    pub fit: [bool; 2],
    /// The program's seed (fields shared by several calls derive from it).
    pub seed: u32,
}

/// Point where a pattern is evaluated.
pub struct At<'a> {
    pub x: f32,
    pub y: f32,
    pub c: &'a Coord,
    pub seed: u32,
}

/// Compile-time hook of a pattern (error message on failure).
pub type PrepFn = fn(&mut Prep) -> Result<(), String>;

/// Field value known at compile time from the parameters (None: computed per pixel).
pub type FoldFn = fn(&str, &[f32]) -> Option<[f32; 3]>;

/// A pattern builtin.
pub struct Brick {
    pub name: &'static str,
    /// Named constant parameters (a trailing `seed` is implicit).
    pub params: &'static [Param],
    /// Record fields: (name, first lane, width).
    pub fields: &'static [(&'static str, u8, u8)],
    /// Coordinate: vec2 only (else float or vec2).
    pub vec2: bool,
    /// Reserved name (a `def` cannot replace it) or overridable like the shapes.
    pub reserved: bool,
    /// Takes a `seed` (last parameter) and draws its own seed.
    pub seeded: bool,
    /// Fields that are distances in units of p (their scale lets fill()/stroke() anti-alias).
    pub dist: &'static [&'static str],
    /// The coordinate is fitted to whole periods with `tile` (else used as is: a function of
    /// its value, like `irregular`).
    pub periodic: bool,
    pub prep: Option<PrepFn>,
    /// Value of a field known at compile time from the parameters (after `prep`), if any.
    pub fold: Option<FoldFn>,
    pub eval: fn(&At, &[f32], &mut [f32]),
}

impl Brick {
    /// A single float field: the call is that float (no `.field` needed).
    pub fn scalar(&self) -> bool {
        self.fields.len() == 1 && self.fields[0].2 == 1
    }

    /// Lanes used by the record.
    pub fn width(&self) -> u8 {
        self.fields.iter().map(|f| f.1 + f.2).max().unwrap_or(1)
    }
}

/// All pattern builtins. Index = `Ty::Rec` / `N::Brick` id.
pub const BRICKS: &[Brick] = &[
    Brick {
        name: "voronoi",
        params: &[r("jitter", 1.0, 0.0, 1.0)],
        fields: &[
            ("f1", 0, 1),
            ("f2", 1, 1),
            ("edge", 2, 1),
            ("id", 3, 1),
            ("cell", 4, 2),
            // the same centre under the name every pattern uses for a position
            ("center", 4, 2),
            ("vtx", 6, 1),
        ],
        vec2: false,
        reserved: true,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            let v = noise::voronoi(a.x, a.y, a.c.per, a.seed, k[0]);
            o[..7].copy_from_slice(&[
                v.f1,
                v.f2,
                v.edge,
                v.id,
                v.cx / a.c.sc[0],
                v.cy / a.c.sc[1],
                v.vtx,
            ]);
        },
    },
    Brick {
        name: "pebble",
        params: &[r("vary", 0.6, 0.0, 1.0), r("round", 0.2, 0.01, 1.0)],
        fields: &[
            ("h", 0, 1),
            ("edge", 1, 1),
            ("id", 2, 1),
            ("size", 3, 1),
            ("center", 4, 2),
        ],
        vec2: false,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &["edge"],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            let v = noise::pebble(a.x, a.y, a.c.per, a.seed, k[0]);
            // a rounded dome: rises over `round` cells from the crease, flat on top
            let t = (v.edge / k[1]).min(1.0);
            o[..6].copy_from_slice(&[
                1.0 - (1.0 - t) * (1.0 - t),
                v.edge,
                v.id,
                v.size,
                v.cx / a.c.sc[0],
                v.cy / a.c.sc[1],
            ]);
        },
    },
    Brick {
        name: "creases",
        params: &[
            i("levels", 3.0, 1.0, 6.0),
            r("width", 0.06, 0.001, 0.5),
            r("fade", 0.55, 0.0, 1.0),
            r("wiggle", 0.25, 0.0, 1.0),
            r("breaks", 0.2, 0.0, 1.0),
            r("round", 0.0, 0.0, 1.0),
        ],
        fields: &[("h", 0, 1), ("line", 1, 1), ("edge", 2, 1), ("id", 3, 1)],
        vec2: false,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &["edge"],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            let v = noise::creases(
                a.x,
                a.y,
                a.c.per,
                a.seed,
                noise::CreaseP {
                    levels: k[0] as u32,
                    width: k[1],
                    fade: k[2],
                    wiggle: k[3],
                    breaks: k[4],
                    round: k[5],
                },
            );
            o[..4].copy_from_slice(&[v.h, v.line, v.edge, v.id]);
        },
    },
    Brick {
        name: "strata",
        params: &[
            i("chips", 2.0, 0.0, 16.0),
            r("shift", 0.3, 0.0, 1.0),
            r("dip", 0.5, 0.0, 1.0),
            r("warp", 0.3, 0.0, 4.0),
            i("levels", 2.0, 1.0, 4.0),
        ],
        fields: &[("h", 0, 1), ("line", 1, 1), ("id", 2, 1), ("t", 3, 1)],
        vec2: false,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            let v = noise::strata(
                a.x,
                a.y,
                a.c.per,
                a.seed,
                noise::StrataP {
                    irr: 0.6,
                    warp: k[3],
                    chips: k[0],
                    shift: k[1],
                    dip: k[2],
                    width: 0.1,
                    levels: k[4] as u32,
                    fade: 0.55,
                },
            );
            o[..4].copy_from_slice(&[v.h, v.line, v.id, v.t]);
        },
    },
    Brick {
        name: "bricks",
        params: BOND,
        fields: BOND_FIELDS,
        vec2: true,
        reserved: true,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: Some(bond_prep),
        fold: None,
        eval: bond,
    },
    Brick {
        name: "tiles",
        params: TILES,
        fields: BOND_FIELDS,
        vec2: true,
        reserved: true,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: Some(bond_prep),
        fold: None,
        eval: bond,
    },
    Brick {
        name: "wood",
        params: &[
            r("rings", 12.0, 0.1, 4096.0),
            i("cut", 0.0, 0.0, 2.0),
            r("depth", 0.6, 0.0, 1e3),
            r("taper", 0.3, -64.0, 64.0),
            r("irr", 0.5, 0.0, 16.0),
            r("pores", 0.0, 0.0, 1e4),
            r("rays", 0.0, 0.0, 1e4),
            r("knots", 0.0, 0.0, 1.0),
            r("early", 0.25, 0.0, 1.0),
            r("diffuse", 0.0, 0.0, 1.0),
        ],
        fields: &[
            ("t", 0, 1),
            ("ring", 1, 1),
            ("pore", 2, 1),
            ("ray", 3, 1),
            ("board", 4, 1),
            ("edge", 5, 1),
            ("knot", 6, 1),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            let wp = WoodP {
                rings: k[0],
                cut: k[1] as u8,
                depth: k[2],
                taper: k[3],
                irr: k[4],
                pores: k[5],
                rays: k[6],
                knots: k[7],
                early: k[8],
                diffuse: k[9],
            };
            let w = natural::wood(a.x, a.y, a.c.per, a.seed, &wp);
            o[..7].copy_from_slice(&[w.t, w.ring, w.pore, w.ray, w.board, w.edge, w.knot]);
        },
    },
    Brick {
        name: "weave",
        params: &[
            i("pat", 0.0, 0.0, 2.0),
            i("a", 2.0, 1.0, 64.0),
            i("b", 1.0, 1.0, 64.0),
            r("w", 0.9, 0.05, 1.0),
            r("irr", 0.3, 0.0, 16.0),
        ],
        fields: &[
            ("h", 0, 1),
            ("warp", 1, 1),
            ("id", 2, 1),
            ("fiber", 3, 1),
            ("gap", 4, 1),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: Some(|x| {
            if x.k[0] == 2.0 {
                x.k[1] = x.k[1].max(3.0); // satin needs at least 3 ends
                let (a, b) = (x.k[1] as u32, x.k[2] as u32);
                if gcd(a, b) != 1 {
                    return Err(format!(
                        "weave: satin needs a step b coprime with a (a={a}, b={b}), else rows lose their warp float"
                    ));
                }
            }
            if x.tile {
                let rep = natural::weave_repeat(&weave_p(x.k));
                if x.c.per.iter().any(|&q| q > 0 && q % rep != 0) {
                    return Err(format!(
                        "weave: with `tile`, the yarn count per image ({:?}) must be a multiple of the pattern repeat {rep}",
                        x.c.per
                    ));
                }
            }
            Ok(())
        }),
        fold: None,
        eval: |a, k, o| {
            let w = natural::weave(a.x, a.y, a.c.per, a.seed, &weave_p(k));
            o[..5].copy_from_slice(&[w.h, w.warp, w.id, w.fiber, w.gap]);
        },
    },
    Brick {
        name: "irregular",
        params: &[r("amount", 0.5, 0.0, 16.0)],
        fields: &[("t", 0, 1)],
        vec2: false,
        reserved: false,
        // with `tile` a linear coordinate is fitted to whole periods and the offset repeats
        periodic: true,
        seeded: true,
        dist: &[],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            o[0] = noise::irregular_p(a.x, k[0], a.seed, a.c.per[0]) / a.c.sc[0];
        },
    },
    Brick {
        name: "scatter",
        params: &[
            r("density", 0.3, 0.0, 1.0),
            r("size", 0.3, 0.01, 2.0),
            r("spin", 1.0, 0.0, 1.0),
            i("n", 1.0, 1.0, 4.0),
            r("cluster", 0.0, 0.0, 1.0),
            r("aspect", 1.0, 0.05, 1.0),
        ],
        fields: &[
            ("mask", 0, 1),
            ("d", 1, 1),
            ("id", 2, 1),
            ("center", 3, 2),
            ("local", 5, 2),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        // `.local` is in spot radii: its scale relative to uv, for a mean-sized spot
        prep: Some(|x| {
            x.out[2] = [
                x.l[0][0].hypot(x.l[0][1]) * x.c.sc[0] / x.k[1],
                x.l[1][0].hypot(x.l[1][1]) * x.c.sc[1] / x.k[1],
            ];
            Ok(())
        }),
        fold: None,
        eval: |a, k, o| {
            let s = noise::scatter_n(
                a.x,
                a.y,
                a.c.per,
                a.seed,
                k[0],
                k[1],
                [k[3], k[4], k[2], k[5]],
            );
            let m = 1.0 - ((s.d - 0.85) / 0.15).clamp(0.0, 1.0);
            // position in the spot, turned by its own angle (up to `spin` turns)
            let (sn, cs) = (std::f32::consts::TAU * k[2] * s.turn).sin_cos();
            let (dx, dy) = ((a.x - s.cx) / s.r.max(1e-6), (a.y - s.cy) / s.r.max(1e-6));
            let far = s.d >= 9.0;
            o[..7].copy_from_slice(&[
                m * m * (3.0 - 2.0 * m),
                s.d,
                s.id,
                s.cx / a.c.sc[0],
                s.cy / a.c.sc[1],
                if far { 9.0 } else { cs * dx + sn * dy },
                if far { 9.0 } else { cs * dy - sn * dx },
            ]);
        },
    },
    Brick {
        name: "cells",
        params: &[],
        fields: &[
            ("id", 0, 1),
            ("local", 1, 2),
            ("cell", 3, 2),
            ("edge", 5, 1),
            ("vtx", 6, 1),
        ],
        vec2: false,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: Some(|x| {
            // `.local` runs 0..1 per cell: its scale relative to uv
            x.out[2] = [
                x.l[0][0].hypot(x.l[0][1]) * x.c.sc[0],
                x.l[1][0].hypot(x.l[1][1]) * x.c.sc[1],
            ];
            Ok(())
        }),
        fold: None,
        // unit cells (a float coordinate: 1D cells); .cell wraps with the tile period
        eval: |a, _, o| {
            let (i, j) = (a.x.floor(), a.y.floor());
            let (fx, fy) = (a.x - i, a.y - j);
            let w = |v: f32, p: i32| if p > 0 { v.rem_euclid(p as f32) } else { v };
            let (ci, cj) = (w(i, a.c.per[0]), w(j, a.c.per[1]));
            let id = noise::u01(noise::h2(ci as i32, cj as i32, a.seed ^ 0xCE11));
            let edge = if a.c.pw == 1 {
                fx.min(1.0 - fx) / a.c.sc[0]
            } else {
                (fx.min(1.0 - fx) / a.c.sc[0]).min(fy.min(1.0 - fy) / a.c.sc[1])
            };
            // to the nearest corner
            let vtx = if a.c.pw == 1 {
                edge
            } else {
                (fx.min(1.0 - fx) / a.c.sc[0]).hypot(fy.min(1.0 - fy) / a.c.sc[1])
            };
            o[..7].copy_from_slice(&[id, fx, fy, ci, cj, edge, vtx]);
        },
    },
    Brick {
        name: "grid",
        params: &[
            i("nx", 1.0, 1.0, 4096.0),
            i("ny", 1.0, 1.0, 4096.0),
            v2("at", 0.0, f32::NEG_INFINITY, f32::INFINITY),
            v2("size", 1.0, f32::NEG_INFINITY, f32::INFINITY),
        ],
        fields: &[
            ("i", 0, 1),
            ("j", 1, 1),
            ("id", 2, 1),
            ("local", 3, 2),
            ("line", 5, 1),
            ("center", 6, 2),
            ("inside", 8, 1),
            ("cell", 9, 2),
        ],
        vec2: true,
        reserved: true,
        periodic: false,
        seeded: false,
        dist: &["line"],
        // k = [nx, ny, at.x, at.y, size.x, size.y]: size becomes the cell size
        prep: Some(|x| {
            x.k[4] = (x.k[4] / x.k[0]).abs().max(1e-9);
            x.k[5] = (x.k[5] / x.k[1]).abs().max(1e-9);
            // scale of `.local` relative to uv (3rd row, read by text())
            x.out = *x.l;
            x.out[2] = [x.l[0][0].abs() / x.k[4], x.l[1][1].abs() / x.k[5]];
            Ok(())
        }),
        fold: Some(|f, k| (f == "cell").then_some([k[4], k[5], 0.0])),
        eval: grid,
    },
    Brick {
        name: "stitches",
        params: &[
            r("pitch", 0.004, 1e-6, f32::INFINITY),
            r("len", 0.7, 0.0, 0.95),
            r("width", 0.0008, 1e-7, f32::INFINITY),
            r("hole", 0.0004, 0.0, f32::INFINITY),
            p("slant", 12.0),
            r("jitter", 0.3, 0.0, 1.0),
        ],
        fields: &[
            ("thread", 0, 1),
            ("h", 1, 1),
            ("hole", 2, 1),
            ("d", 3, 1),
            ("id", 4, 1),
            ("t", 5, 1),
        ],
        vec2: true,
        reserved: false,
        // a function of the distance along the seam (no period to fit)
        periodic: false,
        seeded: true,
        dist: &["d"],
        prep: None,
        fold: None,
        eval: stitches,
    },
    Brick {
        name: "hex",
        params: &[
            r("gap", 0.0, 0.0, 0.9),
            r("bevel", 0.05, 0.0, f32::INFINITY),
        ],
        fields: &[
            ("mask", 0, 1),
            ("id", 1, 1),
            ("edge", 2, 1),
            ("local", 3, 2),
            ("cell", 5, 2),
            ("center", 7, 2),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &["edge"],
        // rows of unit-wide cells, √3/2 apart, every other one shifted by half a cell
        prep: Some(hex_prep),
        fold: None,
        eval: hex,
    },
    Brick {
        name: "herringbone",
        params: PARQUET,
        fields: PARQUET_FIELDS,
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &["edge"],
        // the pattern repeats every 2n plank widths on both axes
        prep: Some(|x| {
            let n = 2.0 * x.k[0];
            fit_rows(x, n, n, 0.0)
        }),
        fold: None,
        eval: herringbone,
    },
    Brick {
        name: "chevron",
        params: PARQUET,
        fields: PARQUET_FIELDS,
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &["edge"],
        // two columns of planks cut at 45° by the row height
        prep: Some(|x| fit_rows(x, 2.0 * x.k[0] * FRAC_1_SQRT_2, SQRT_2, 0.0)),
        fold: None,
        eval: chevron,
    },
    Brick {
        name: "strands",
        params: &[
            r("len", 3.0, 0.1, 8.0),
            r("width", 0.12, 0.005, 2.0),
            p("angle", 90.0),
            r("flow", 0.35, 0.0, 1.0),
            r("freq", 2.0, 0.0, 32.0),
            r("taper", 0.8, 0.0, 1.0),
            i("n", 2.0, 1.0, 4.0),
            i("field", 0.0, 0.0, 15.0),
        ],
        fields: &[
            ("h", 0, 1),
            ("t", 1, 1),
            ("id", 2, 1),
            ("mask", 3, 1),
            ("root", 4, 2),
            // the flow direction here (unit, p axes): `comb = s.dir` leans fur shells with it
            ("dir", 6, 2),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        // the flow lives in uv: calls with the same `field` bend the same way, whatever their scale
        prep: Some(|x| {
            let f = x.k[7] as u32;
            x.k[7] =
                (noise::hash_u32(x.seed ^ f.wrapping_mul(0x51ED_27A3) ^ 0xF10) & 0xFF_FFFF) as f32;
            Ok(())
        }),
        fold: None,
        eval: strands,
    },
    Brick {
        name: "panels",
        params: &[
            i("depth", 4.0, 1.0, 8.0),
            r("min", 0.12, 0.01, 0.5),
            r("gap", 0.02, 0.0, 0.5),
            r("bevel", 0.02, 0.0, f32::INFINITY),
        ],
        fields: &[
            ("mask", 0, 1),
            ("id", 1, 1),
            ("edge", 2, 1),
            ("local", 3, 2),
            ("center", 5, 2),
            ("size", 7, 2),
            ("level", 9, 1),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &["edge"],
        prep: None,
        fold: None,
        eval: panels,
    },
    Brick {
        name: "rosettes",
        params: &[
            i("n", 5.0, 1.0, 12.0),
            r("size", 0.3, 0.05, 0.6),
            r("width", 0.55, 0.0, 1.0),
            r("open", 0.4, 0.0, 0.9),
            i("dots", 0.0, 0.0, 3.0),
            r("gap", 0.08, 0.0, 0.5),
            r("vary", 0.4, 0.0, 1.0),
            r("warp", 0.3, 0.0, 1.0),
            r("solo", 0.1, 0.0, 1.0),
            r("flecks", 0.5, 0.0, 1.0),
        ],
        fields: &[
            ("ring", 0, 1),
            ("inner", 1, 1),
            ("spot", 2, 1),
            ("id", 3, 1),
            ("d", 4, 1),
            ("center", 5, 2),
            ("patch", 7, 1),
        ],
        vec2: true,
        reserved: false,
        periodic: true,
        seeded: true,
        dist: &[],
        prep: None,
        fold: None,
        eval: |a, k, o| {
            let v = noise::rosettes(a.x, a.y, a.c.per, a.seed, ros_params(k));
            o[..8].copy_from_slice(&[
                v.ring,
                v.inner,
                v.spot,
                v.id,
                v.d,
                v.cx / a.c.sc[0],
                v.cy / a.c.sc[1],
                v.patch,
            ]);
        },
    },
];

fn ros_params(k: &[f32]) -> noise::RosP {
    noise::RosP {
        n: k[0],
        size: k[1],
        width: k[2],
        open: k[3],
        jitter: 0.6,
        dots: k[4],
        wobble: 0.5,
        gap: k[5],
        vary: k[6],
        warp: k[7],
        solo: k[8],
        flecks: k[9],
    }
}

/// `rosettes(vec3)`: [`noise::rosettes3`] at mesh position `p` with surface normal `nrm`, written
/// in the record lanes of `rosettes` (`b`).
pub fn rosettes3(b: &Brick, p: [f32; 3], nrm: [f32; 3], k: &[f32], seed: u32, o: &mut [f32]) {
    debug_assert_eq!(b.name, "rosettes");
    let l = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
    let nrm = if l > 1e-6 {
        nrm.map(|x| x / l)
    } else {
        [0.0, 0.0, 1.0]
    };
    let v = noise::rosettes3(p, nrm, seed, ros_params(k));
    o[..8].copy_from_slice(&[v.ring, v.inner, v.spot, v.id, v.d, v.cx, v.cy, v.patch]);
}

/// Recursive cuts of each unit cell (hull plating): each level halves the panel across its
/// longer side at 1/4, 1/3, 1/2, 2/3 or 3/4, never below `min`; deeper levels stop more often.
fn panels(a: &At, k: &[f32], o: &mut [f32]) {
    let (depth, min, gap, bevel) = (k[0] as u32, k[1], k[2], k[3]);
    let (i, j) = (a.x.floor(), a.y.floor());
    let ci = fold_per(i as i32, a.c.per[0]);
    let cj = fold_per(j as i32, a.c.per[1]);
    let mut h = noise::h2(ci, cj, a.seed ^ 0x9A4E);
    let (mut lo, mut hi) = ([i, j], [i + 1.0, j + 1.0]);
    let mut level = 0.0;
    for d in 0..depth {
        let r = |n: u32| noise::u01(noise::hash_u32(h ^ n));
        if d > 0 && r(7) < 0.12 * d as f32 {
            break;
        }
        let size = [hi[0] - lo[0], hi[1] - lo[1]];
        let mut ax = if size[0] > 1.5 * size[1] {
            0
        } else if size[1] > 1.5 * size[0] {
            1
        } else {
            (r(3) < 0.5) as usize
        };
        if size[ax] < 2.0 * min {
            ax = 1 - ax;
            if size[ax] < 2.0 * min {
                break;
            }
        }
        const CUTS: [f32; 5] = [0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75];
        let mut t = CUTS[(noise::hash_u32(h ^ 11) % 5) as usize];
        if size[ax] * t.min(1.0 - t) < min {
            t = 0.5;
        }
        let cut = lo[ax] + t * size[ax];
        let p = if ax == 0 { a.x } else { a.y };
        if p < cut {
            hi[ax] = cut;
            h = noise::hash_u32(h ^ 0x51);
        } else {
            lo[ax] = cut;
            h = noise::hash_u32(h ^ 0xA3);
        }
        level += 1.0;
    }
    let e = (a.x - lo[0])
        .min(hi[0] - a.x)
        .min(a.y - lo[1])
        .min(hi[1] - a.y);
    let m = ((e - 0.5 * gap) / bevel.max(1e-6)).clamp(0.0, 1.0);
    let sc = 0.5 * (a.c.sc[0] + a.c.sc[1]);
    let size = [hi[0] - lo[0], hi[1] - lo[1]];
    o[..10].copy_from_slice(&[
        m * m * (3.0 - 2.0 * m),
        noise::u01(noise::hash_u32(h ^ 0x1D)),
        e / sc,
        (a.x - lo[0]) / size[0],
        (a.y - lo[1]) / size[1],
        0.5 * (lo[0] + hi[0]) / a.c.sc[0],
        0.5 * (lo[1] + hi[1]) / a.c.sc[1],
        size[0] / a.c.sc[0],
        size[1] / a.c.sc[1],
        level,
    ]);
}

use std::f32::consts::{FRAC_1_SQRT_2, SQRT_2};

/// Planks `n` widths long; joints (`mortar`, `bevel`) in plank widths.
const PARQUET: &[Param] = &[
    i("n", 4.0, 2.0, 16.0),
    r("mortar", 0.04, 0.0, 0.9),
    r("bevel", 0.04, 0.0, f32::INFINITY),
];
const PARQUET_FIELDS: &[(&str, u8, u8)] = &[
    ("mask", 0, 1),
    ("id", 1, 1),
    ("edge", 2, 1),
    ("local", 3, 2),
    ("center", 5, 2),
    ("dir", 7, 1),
];

/// A plank under a point: distance to its border `e` (plank widths), position along /
/// across it, centre (pattern units), direction 0/1.
struct Plank {
    e: f32,
    along: f32,
    across: f32,
    c: [f32; 2],
    dir: f32,
}

/// Writes a [`Plank`]; its id hashes the centre wrapped by the pattern's period.
fn plank(a: &At, k: &[f32], p: Plank, period: [f32; 2], o: &mut [f32]) {
    let Plank {
        e,
        along,
        across,
        c,
        dir,
    } = p;
    let w = |v: f32, p: f32| if p > 0.0 { v.rem_euclid(p) } else { v };
    let (cx, cy) = (w(c[0], period[0]), w(c[1], period[1]));
    let h = noise::h2(
        (cx * 4.0).round() as i32,
        (cy * 4.0).round() as i32,
        a.seed ^ 0x9A7 ^ (dir as u32) << 7,
    );
    let m = ((e - 0.5 * k[1]) / k[2].max(1e-6)).clamp(0.0, 1.0);
    let sc = 0.5 * (a.c.sc[0] + a.c.sc[1]);
    o[..8].copy_from_slice(&[
        m * m * (3.0 - 2.0 * m),
        noise::u01(h),
        e / sc,
        along,
        across,
        c[0] / a.c.sc[0],
        c[1] / a.c.sc[1],
        dir,
    ]);
}

/// Herringbone of n × 1 planks: a horizontal plank [0, n] × [0, 1] and a vertical one
/// [n, n + 1] × [1 - n, 1] repeated on the lattice (1, 1), (n, -n).
fn herringbone(a: &At, k: &[f32], o: &mut [f32]) {
    let n = k[0];
    let (x, y) = (a.x, a.y);
    let period = [2.0 * n * a.c.per[0] as f32, 2.0 * n * a.c.per[1] as f32];
    // horizontal plank: its bottom row is floor(y), its start steps by 2n along x
    let oy = y.floor();
    let ox = oy + 2.0 * n * ((x - oy) / (2.0 * n)).floor();
    if x - ox < n {
        let (lx, ly) = (x - ox, y - oy);
        let e = lx.min(n - lx).min(ly).min(1.0 - ly);
        let c = [ox + 0.5 * n, oy + 0.5];
        let p = Plank {
            e,
            along: lx / n,
            across: ly,
            c,
            dir: 0.0,
        };
        return plank(a, k, p, period, o);
    }
    // vertical plank: its column is floor(x) - n, its bottom steps by 2n along y
    let ox = x.floor() - n;
    let b = ((ox - y - n + 1.0) / (2.0 * n)).ceil();
    let oy = ox - 2.0 * n * b;
    let (lx, ly) = (x - ox - n, y - oy - (1.0 - n));
    let e = lx.min(1.0 - lx).min(ly).min(n - ly);
    let c = [ox + n + 0.5, oy + 1.0 - 0.5 * n];
    let p = Plank {
        e,
        along: ly / n,
        across: lx,
        c,
        dir: 1.0,
    };
    plank(a, k, p, period, o)
}

/// Chevron: columns of planks n widths long cut at 45°, slanting up then down, so the
/// joints of two columns meet in a V on the column line.
fn chevron(a: &At, k: &[f32], o: &mut [f32]) {
    let n = k[0];
    let wc = n * FRAC_1_SQRT_2;
    let col = (a.x / wc).floor();
    let xl = a.x - col * wc;
    let up = col.rem_euclid(2.0) < 0.5;
    let ys = a.y + if up { xl - 0.5 * wc } else { 0.5 * wc - xl };
    let row = (ys / SQRT_2).floor();
    let across = ys / SQRT_2 - row;
    // across the plank: width 1 perpendicular to its slant; along: to the column lines
    let e = (across.min(1.0 - across)).min(xl.min(wc - xl));
    let c = [(col + 0.5) * wc, (row + 0.5) * SQRT_2];
    let period = [2.0 * wc * a.c.per[0] as f32, SQRT_2 * a.c.per[1] as f32];
    let dir = if up { 0.0 } else { 1.0 };
    let p = Plank {
        e,
        along: xl / wc,
        across,
        c,
        dir,
    };
    plank(a, k, p, period, o)
}

/// Strands (fur, hair, grass): `n` roots per unit cell, each a tapered stroke `len` cells
/// long made of two segments that follow a flow field (`angle` turned by up to `flow` half
/// turns of a smooth noise of frequency `freq`); the topmost strand under the point wins.
fn strands(a: &At, k: &[f32], o: &mut [f32]) {
    let (len, width, angle, flow, freq, taper) = (k[0], k[1], k[2], k[3], k[4], k[5]);
    let n = k[6] as u32;
    let per = a.c.per;
    // flow noise over uv (`freq` cycles across the image, whole ones when tiled), shared by
    // the calls of the same `field`
    let tiled = per[0] > 0 || per[1] > 0;
    let fp = if tiled {
        (freq.round() as i32).max(1)
    } else {
        0
    };
    let fq = if tiled { fp as f32 } else { freq };
    let fseed = k[7] as u32;
    let seed = a.seed;
    let dir = |x: f32, y: f32| {
        let f = match a.c.uv(x, y) {
            Some([u, v]) => noise::perlin(u * fq, v * fq, [fp; 2], fseed) - 0.5,
            None => 0.0,
        };
        let t = (angle + flow * 360.0 * f).to_radians();
        (t.cos(), t.sin())
    };
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| {
        let (dx, dy) = (bx - ax, by - ay);
        let l2 = (dx * dx + dy * dy).max(1e-12);
        let s = (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0);
        ((px - ax - s * dx).hypot(py - ay - s * dy), s)
    };
    let reach = (len + width).ceil() as i32;
    let (cx, cy) = (a.x.floor() as i32, a.y.floor() as i32);
    let mut best = [0.0f32; 6];
    for j in cy - reach..=cy + reach {
        for i in cx - reach..=cx + reach {
            for r in 0..n {
                let h = noise::h2(
                    fold_per(i, per[0]),
                    fold_per(j, per[1]),
                    seed ^ r.wrapping_mul(0x9E37),
                );
                let (x0, y0) = (
                    i as f32 + noise::u01(h),
                    j as f32 + noise::u01(noise::hash_u32(h ^ 1)),
                );
                if (a.x - x0).hypot(a.y - y0) > len + width {
                    continue;
                }
                let l = 0.5 * len * (0.75 + 0.5 * noise::u01(noise::hash_u32(h ^ 2)));
                let (d0x, d0y) = dir(x0, y0);
                let (x1, y1) = (x0 + d0x * l, y0 + d0y * l);
                let (d1x, d1y) = dir(x1, y1);
                let (x2, y2) = (x1 + d1x * l, y1 + d1y * l);
                let (e0, s0) = seg(a.x, a.y, x0, y0, x1, y1);
                let (e1, s1) = seg(a.x, a.y, x1, y1, x2, y2);
                let (e, t) = if e0 <= e1 {
                    (e0, 0.5 * s0)
                } else {
                    (e1, 0.5 + 0.5 * s1)
                };
                let w = 0.5 * width * (1.0 - taper * t);
                if e >= w {
                    continue;
                }
                let m = 1.0 - e / w.max(1e-6);
                let hgt = m.sqrt() * (1.0 - 0.35 * t);
                if hgt > best[0] {
                    best = [hgt, t, noise::u01(noise::hash_u32(h ^ 3)), 1.0, x0, y0];
                }
            }
        }
    }
    let cov = (best[0] * 4.0).min(1.0);
    let (dx, dy) = dir(a.x, a.y);
    o[..8].copy_from_slice(&[
        best[0],
        best[1],
        best[2],
        cov,
        best[4] / a.c.sc[0],
        best[5] / a.c.sc[1],
        dx,
        dy,
    ]);
}

/// Rows of hexagons; with `tile`, the cell count (within ±25 % of the asked one, an even
/// row count) that keeps them closest to regular: `pos*6` on a square tile gets 7 × 8.
fn hex_prep(x: &mut Prep) -> Result<(), String> {
    fit_rows(x, 1.0, HEX_H, 0.5)?;
    let [n0, m0] = x.c.per;
    if !x.tile || n0 <= 0 || m0 <= 0 || x.fit != [true; 2] {
        return Ok(());
    }
    // asked size of the image in cells (columns, rows)
    let (px, py) = (n0 as f32 / x.c.sc[0], m0 as f32 * HEX_H / x.c.sc[1]);
    if px > 1e5 {
        return Err("hex: more than 100000 cells across the picture; use a smaller multiplier".into());
    }
    let mut best = (f32::MAX, n0, m0);
    let lo = ((px * 0.8).floor() as i32).max(1);
    for n in lo..=((px * 1.25).ceil() as i32).max(lo) {
        let rows = n as f32 * py / (px * HEX_H);
        for m in [
            (rows / 2.0).floor() as i32 * 2,
            (rows / 2.0).ceil() as i32 * 2,
        ] {
            if m < 2 {
                continue;
            }
            let stretch = ((n as f32 / px) / (m as f32 * HEX_H / py)).ln().abs();
            let cost = stretch + 0.25 * (n as f32 / px).ln().abs();
            if cost < best.0 {
                best = (cost, n, m);
            }
        }
    }
    let (_, n, m) = best;
    x.c.sc = [n as f32 / px, m as f32 * HEX_H / py];
    x.c.per = [n, m];
    x.out[2] = [
        x.out[2][0] / n0 as f32 * n as f32,
        x.out[2][1] / m0 as f32 * m as f32,
    ];
    Ok(())
}

/// Row spacing of the hexagon grid: the hexagons are regular, one unit across the flats.
const HEX_H: f32 = 0.866_025_4;

/// Hexagonal cells (pointy top), one unit across the flats: the nearest centre of the
/// lattice, the distance to the cell's border from the two nearest centres (all neighbours
/// are one unit away, so the border is their bisector).
fn hex(a: &At, k: &[f32], o: &mut [f32]) {
    let r0 = (a.y / HEX_H).floor() as i32;
    let (mut d1, mut d2) = (f32::MAX, f32::MAX);
    let mut best = (0i32, 0i32, 0.0f32, 0.0f32);
    for r in r0 - 1..=r0 + 1 {
        let off = 0.5 * r.rem_euclid(2) as f32;
        let cy = (r as f32 + 0.5) * HEX_H;
        let c0 = (a.x - 0.5 - off).round() as i32;
        for c in c0 - 1..=c0 + 1 {
            let cx = c as f32 + 0.5 + off;
            let d = (a.x - cx).powi(2) + (a.y - cy).powi(2);
            if d < d1 {
                d2 = d1;
                d1 = d;
                best = (c, r, cx, cy);
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    let (c, r, cx, cy) = best;
    let (ci, ri) = (fold_per(c, a.c.per[0]), fold_per(r, a.c.per[1]));
    let id = noise::u01(noise::h2(ci, ri, a.seed ^ 0x4E7));
    // to the border in cell units, then in units of p
    let e = 0.5 * (d2 - d1);
    let m = ((e - 0.5 * k[0]) / k[1].max(1e-6)).clamp(0.0, 1.0);
    let sc = 0.5 * (a.c.sc[0] + a.c.sc[1]);
    o[..9].copy_from_slice(&[
        m * m * (3.0 - 2.0 * m),
        id,
        e / sc,
        a.x - cx,
        a.y - cy,
        ci as f32,
        ri as f32,
        cx / a.c.sc[0],
        cy / a.c.sc[1],
    ]);
}

fn fold_per(i: i32, p: i32) -> i32 {
    if p > 0 {
        i.rem_euclid(p)
    } else {
        i
    }
}

/// One rectangle of nx x ny cells: index, local position, distance to the lines; outside, the
/// distance to the rectangle (the frame keeps its full thickness), `.local` and `.center` far
/// away so that a text() draws nothing there.
/// `stitches(vec2(along, across))`: a row of stitches along x, centred on y = 0, one per
/// `pitch` (same units as the coordinate). Each stitch is a capsule `len` × pitch long and
/// `width` wide, turned by `slant` degrees (a saddle stitch leans), its length and angle
/// varied by `jitter`; a needle hole of radius `hole` at each end. `len=0`: holes only (a
/// perforation, rivet or lacing row). Fields: `thread` mask, `h` its rounded height (0..1),
/// `hole` mask, `d` signed distance to the thread, `id` per stitch, `t` position along it.
fn stitches(a: &At, k: &[f32], o: &mut [f32]) {
    let (pitch, len, w, hr, slant, jit) = (k[0], k[1], k[2], k[3], k[4], k[5]);
    let (x, y) = (a.x, a.y);
    let c0 = (x / pitch).floor();
    let (mut best_d, mut best_h, mut best_t, mut best_id) = (f32::INFINITY, 0.0f32, 0.0f32, 0.0);
    let mut hole_d = f32::INFINITY;
    // the stitch of this cell and its neighbours (a leaning stitch may reach over)
    for dc in [-1.0f32, 0.0, 1.0] {
        let c = c0 + dc;
        let r = noise::u01(noise::h2(c as i32, 0x5717, a.seed)) * 2.0 - 1.0;
        let ang = (slant * (1.0 + 0.5 * jit * r)).to_radians();
        let half = 0.5 * len * pitch * (1.0 + 0.15 * jit * r);
        let (u, v) = (x - (c + 0.5) * pitch, y);
        let (cs, sn) = (ang.cos(), ang.sin());
        let (u2, v2) = (u * cs + v * sn, -u * sn + v * cs);
        if len > 0.0 {
            // capsule: a segment of half length `half - w/2`, radius w/2
            let du = (u2.abs() - (half - 0.5 * w).max(0.0)).max(0.0);
            let dc_ = (du * du + v2 * v2).sqrt();
            let d = dc_ - 0.5 * w;
            if d < best_d {
                best_d = d;
                let round = (1.0 - (dc_ / (0.5 * w)).powi(2)).max(0.0).sqrt();
                best_t = (0.5 + u2 / (2.0 * half.max(1e-9))).clamp(0.0, 1.0);
                // the ends dive into their holes
                let end = (0.5 - (best_t - 0.5).abs()) * 2.0 * half / w.max(1e-9);
                best_h = round * smooth(0.0, 1.2, end);
                best_id = noise::u01(noise::h2(c as i32, 0x1D, a.seed));
            }
            for e in [-half, half] {
                hole_d = hole_d.min(((u2 - e).powi(2) + v2 * v2).sqrt());
            }
        } else {
            hole_d = hole_d.min((u * u + v * v).sqrt());
            if dc == 0.0 {
                best_id = noise::u01(noise::h2(c as i32, 0x1D, a.seed));
            }
        }
    }
    // anti-aliased edges: a tenth of the thread width
    let aa = (0.1 * w).max(1e-9);
    let thread = if len > 0.0 {
        1.0 - smooth(-aa, aa, best_d)
    } else {
        0.0
    };
    let hole = if hr > 0.0 {
        // the pit, and the leather pulled down around it by the thread
        (1.0 - smooth(0.6 * hr, hr, hole_d)).max(0.35 * (1.0 - smooth(hr, 3.0 * hr, hole_d)))
    } else {
        0.0
    };
    o[..6].copy_from_slice(&[thread, best_h * thread, hole, best_d, best_id, best_t]);
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn grid(a: &At, k: &[f32], o: &mut [f32]) {
    let (n, at, cell) = ([k[0], k[1]], [k[2], k[3]], [k[4], k[5]]);
    let (u, v) = ((a.x - at[0]) / cell[0], (a.y - at[1]) / cell[1]);
    let (i, j) = (u.floor(), v.floor());
    if i >= 0.0 && i < n[0] && j >= 0.0 && j < n[1] {
        let (lx, ly) = (u - i, v - j);
        let line = (lx.min(1.0 - lx) * cell[0]).min(ly.min(1.0 - ly) * cell[1]);
        let (cx, cy) = (at[0] + (i + 0.5) * cell[0], at[1] + (j + 0.5) * cell[1]);
        o[..11].copy_from_slice(&[
            i,
            j,
            j * n[0] + i,
            lx,
            ly,
            line,
            cx,
            cy,
            1.0,
            cell[0],
            cell[1],
        ]);
    } else {
        let dx = (-u).max(u - n[0]).max(0.0) * cell[0];
        let dy = (-v).max(v - n[1]).max(0.0) * cell[1];
        o[..11].copy_from_slice(&[
            -1.0,
            -1.0,
            -1.0,
            -9.0,
            -9.0,
            dx.hypot(dy),
            1e9,
            1e9,
            0.0,
            cell[0],
            cell[1],
        ]);
    }
}

use crate::util::gcd;

fn weave_p(k: &[f32]) -> WeaveP {
    WeaveP {
        pat: k[0] as u8,
        a: k[1] as i32,
        b: k[2] as i32,
        w: k[3],
        irr: k[4],
    }
}

const BOND: &[Param] = &[
    r("w", 2.0, 1e-3, f32::INFINITY),
    r("h", 1.0, 1e-3, f32::INFINITY),
    p("mortar", 0.06),
    p("offset", 0.5),
    r("jitter", 0.0, 0.0, 1.0),
    r("bevel", 0.06, 0.0, f32::INFINITY),
];
const TILES: &[Param] = &[
    r("w", 1.0, 1e-3, f32::INFINITY),
    r("h", 1.0, 1e-3, f32::INFINITY),
    p("mortar", 0.06),
    p("offset", 0.0),
    r("jitter", 0.0, 0.0, 1.0),
    r("bevel", 0.06, 0.0, f32::INFINITY),
];
const BOND_FIELDS: &[(&str, u8, u8)] = &[
    ("mask", 0, 1),
    ("id", 1, 1),
    ("edge", 2, 1),
    ("local", 3, 2),
    ("cell", 5, 2),
];

/// Bond period: whole bricks per image (rows a multiple of the offset repeat) with `tile`,
/// otherwise p is used as is. `.local` keeps its scale relative to uv (read by text()).
fn bond_prep(x: &mut Prep) -> Result<(), String> {
    let (w, h, off) = (x.k[0], x.k[1], x.k[3]);
    fit_rows(x, w, h, off)
}

/// Rows of cells `w` × `h`, every other row shifted by `off`: with `tile`, whole cells per
/// image (the row count a multiple of the shift's repeat).
fn fit_rows(x: &mut Prep, w: f32, h: f32, off: f32) -> Result<(), String> {
    let l = x.l;
    let mut per = [0i32; 2];
    let (px, py) = (
        crate::eval::axis_scale(l[0]).unwrap_or(0.0),
        crate::eval::axis_scale(l[1]).unwrap_or(0.0),
    );
    if x.tile {
        if x.fit[0] && px > 1e-4 {
            let n = (px / w).round().max(1.0);
            x.c.sc[0] = n * w / px;
            per[0] = n as i32;
        }
        if x.fit[1] && py > 1e-4 {
            let mut m = 1.0;
            while m < 8.0 && ((off * m).fract() > 0.02 && (off * m).fract() < 0.98) {
                m += 1.0;
            }
            let n = ((py / h / m).round().max(1.0)) * m;
            x.c.sc[1] = n * h / py;
            per[1] = n as i32;
        }
    } else {
        x.c.sc = [1.0, 1.0];
    }
    x.c.per = per;
    x.out = *l;
    x.out[2] = [px * x.c.sc[0] / w, py * x.c.sc[1] / h];
    Ok(())
}

fn bond(a: &At, k: &[f32], o: &mut [f32]) {
    let bp = BrkP {
        w: k[0],
        h: k[1],
        mortar: k[2],
        offset: k[3],
        jitter: k[4],
        bevel: k[5],
        per: a.c.per,
        seed: a.seed,
    };
    let b = noise::bricks(a.x, a.y, &bp);
    o[..7].copy_from_slice(&[b.mask, b.id, b.edge, b.lx, b.ly, b.col, b.row]);
}

/// Lanes of an evaluated value: wide enough for a vec3 and for every record.
pub const LANES: usize = {
    let mut w = 3;
    let mut i = 0;
    while i < BRICKS.len() {
        let f = BRICKS[i].fields;
        let mut j = 0;
        while j < f.len() {
            let e = (f[j].1 + f[j].2) as usize;
            if e > w {
                w = e;
            }
            j += 1;
        }
        i += 1;
    }
    w
};

/// Registry id of a pattern name.
pub fn find(name: &str) -> Option<u8> {
    BRICKS.iter().position(|b| b.name == name).map(|i| i as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_is_documented() {
        // SPEC.md is what authors (and models) read: each entry, parameter and field appears
        for b in BRICKS {
            // the main page, or the second one for the stylised patterns
            let key = format!("`{}(", b.name);
            let doc = [crate::SPEC, crate::SPEC_MORE]
                .into_iter()
                .find(|d| d.contains(&key))
                .unwrap_or_else(|| panic!("SPEC lacks `{}(", b.name));
            let line = doc[doc.find(&key).unwrap()..].lines().next().unwrap();
            // a variant documented as "same" as the previous entry lists only its defaults
            let same = line.contains(": same");
            for q in b.params {
                // `name=default`, `name=` for a vec2, or a plain positional `, name,`
                let d = if q.w == 2 {
                    format!("{}=", q.name)
                } else {
                    format!("{}={}", q.name, q.def)
                };
                let positional = line.contains(&format!(", {},", q.name));
                assert!(
                    line.contains(&d) || positional || same,
                    "{}: SPEC lacks {d}",
                    b.name
                );
            }
            for f in b.fields.iter().filter(|_| !b.scalar() && !same) {
                assert!(line.contains(&format!("`.{}`", f.0)), "{}.{}", b.name, f.0);
            }
        }
    }

    #[test]
    fn hex_cells_are_regular() {
        let c = Coord {
            p: crate::eval::N::Uv,
            pw: 2,
            sc: [1.0, 1.0],
            per: [0, 0],
            d: [[1.0, 0.0], [0.0, 1.0]],
        };
        let at = |x: f32, y: f32| {
            let mut o = [0.0f32; LANES];
            hex(
                &At {
                    x,
                    y,
                    c: &c,
                    seed: 1,
                },
                &[0.0, 0.05],
                &mut o,
            );
            o
        };
        let h = HEX_H;
        // centre: half a unit from every flat side, full mask
        let o = at(0.5, h / 2.0);
        assert!((o[2] - 0.5).abs() < 1e-5 && o[0] > 0.999, "{o:?}");
        assert!(o[3].abs() < 1e-6 && o[4].abs() < 1e-6);
        // between two centres of a row, and at a corner (three cells meet): on the border
        assert!(at(1.0, h / 2.0)[2] < 1e-5);
        let corner = at(1.0, h / 2.0 + 0.5 / 3f32.sqrt());
        assert!(corner[2] < 1e-4, "{corner:?}");
        // the six neighbours are one unit away: the next row is shifted by half a cell
        let up = at(1.0, 1.5 * h);
        assert!((up[7] - 1.0).abs() < 1e-5 && (up[8] - 1.5 * h).abs() < 1e-5);
        assert_ne!(at(0.5, h / 2.0)[1], up[1]);
        // inside one cell, one id
        assert_eq!(at(0.4, 0.5)[1], at(0.6, 0.3)[1]);
    }

    #[test]
    fn tiled_hexagons_stay_regular() {
        // pos*6 on a square tile: 6 × 6 would stretch rows by 15 %; 7 × 8 stays within 1 %
        let l: crate::eval::Lin = [[6.0, 0.0], [0.0, 6.0], [0.0; 2]];
        let mut c = Coord {
            p: crate::eval::N::Uv,
            pw: 2,
            sc: [1.0, 1.0],
            per: [0, 0],
            d: [[1.0, 0.0], [0.0, 1.0]],
        };
        let mut k = [0.0, 0.05];
        let mut x = Prep {
            k: &mut k,
            c: &mut c,
            l: &l,
            out: [[0.0; 2]; 3],
            tile: true,
            fit: [true; 2],
            seed: 1,
        };
        hex_prep(&mut x).unwrap();
        let (sc, per) = (x.c.sc, x.c.per);
        assert_eq!(per[1] % 2, 0, "{per:?}");
        // cells across the image over rows × row height: the image's own aspect (1)
        let ratio = per[0] as f32 / (per[1] as f32 * HEX_H);
        assert!((ratio - 1.0).abs() < 0.02, "{per:?} {ratio}");
        assert!((sc[0] / sc[1] - 1.0).abs() < 0.02, "{sc:?}");
    }

    #[test]
    fn parquet_planks_cover_the_plane() {
        let c = Coord {
            p: crate::eval::N::Uv,
            pw: 2,
            sc: [1.0, 1.0],
            per: [0, 0],
            d: [[1.0, 0.0], [0.0, 1.0]],
        };
        for (f, n) in [
            (herringbone as fn(&At, &[f32], &mut [f32]), 3.0),
            (chevron, 4.0),
        ] {
            let mut h = 0x1234u32;
            for _ in 0..4000 {
                h = noise::hash_u32(h);
                let x = noise::u01(h) * 40.0 - 20.0;
                h = noise::hash_u32(h);
                let y = noise::u01(h) * 40.0 - 20.0;
                let mut o = [0.0f32; LANES];
                f(
                    &At {
                        x,
                        y,
                        c: &c,
                        seed: 1,
                    },
                    &[n, 0.0, 0.05],
                    &mut o,
                );
                // inside one plank: position along and across in 0..1, border distance >= 0
                assert!(
                    (0.0..=1.0).contains(&o[3]) && (0.0..=1.0).contains(&o[4]),
                    "{x},{y}: {o:?}"
                );
                assert!(o[2] >= -1e-4 && o[2] <= 0.5 + 1e-4, "{x},{y}: {o:?}");
                // the plank's centre lies within half its length (and a width, for the 45° cuts)
                assert!(
                    (o[5] - x).hypot(o[6] - y) <= 0.5 * n + 1.0,
                    "{x},{y}: {o:?}"
                );
            }
        }
    }

    #[test]
    fn registry_is_consistent() {
        for (n, b) in BRICKS.iter().enumerate() {
            assert_eq!(find(b.name), Some(n as u8));
            assert!(b.width() as usize <= LANES, "{}", b.name);
            for (j, f) in b.fields.iter().enumerate() {
                assert!(f.2 >= 1 && f.2 <= 3, "{}.{}", b.name, f.0);
                assert!(
                    !b.fields[..j].iter().any(|g| g.0 == f.0),
                    "{}.{}",
                    b.name,
                    f.0
                );
            }
            for q in b.params {
                assert!(
                    q.name != "seed" && q.apply(q.def) == q.def,
                    "{}.{}",
                    b.name,
                    q.name
                );
            }
        }
    }
}
