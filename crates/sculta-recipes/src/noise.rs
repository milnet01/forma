//! Procedural noises and patterns, all tileable.
//!
//! CONTRACT (frozen, used by eval.rs):
//! - Coordinates (x, y) are already scaled: 1 unit = 1 lattice cell.
//! - `per = [px, py]`: integer lattice period on each axis. 0 = no repetition.
//!   When per > 0, the result must be EXACTLY periodic: f(x + px, y) == f(x, y).
//!   (Lattice indices are wrapped with rem_euclid(per) before hashing.)
//! - `seed`: u32 seed; two different seeds give decorrelated noises.
//! - All functions are pure, allocation-free, fast (called millions of times).

/// Fast, good-quality integer hash (lowbias32 / pcg style).
#[inline]
pub fn hash_u32(x: u32) -> u32 {
    // lowbias32 (Chris Wellons).
    let mut x = x;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Hash of two integer indices + seed.
#[inline]
pub fn h2(ix: i32, iy: i32, seed: u32) -> u32 {
    hash_u32((ix as u32).wrapping_mul(0x9E37_79B1) ^ row_hash(iy, seed))
}

/// Hash -> uniform float in [0, 1).
#[inline]
pub fn u01(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Irregular spacing of a 1D coordinate (growth rings, strata, row heights): returns `t` shifted
/// by slow trends plus step-to-step variation, so that unit steps of the result are 0.5x..2x
/// wide at `irr = 1`. A function of `t` alone: every step keeps its width wherever it is read.
pub fn irregular(t: f32, irr: f32, seed: u32) -> f32 {
    irregular_p(t, irr, seed, 0)
}

/// [`irregular`] that repeats every `per` units of t (0: never): the offset is periodic, so
/// whole bands stay whole across a tile seam.
pub fn irregular_p(t: f32, irr: f32, seed: u32, per: i32) -> f32 {
    if irr <= 0.0 {
        return t;
    }
    // frequency f rounded to whole periods over `per`
    let fit = |f: f32| {
        if per > 0 {
            let n = ((per as f32 * f).round() as i32).max(1);
            (n as f32 / per as f32, [n, 0])
        } else {
            (f, [0, 0])
        }
    };
    let (f1, p1) = fit(0.11);
    let (f2, p2) = fit(0.9);
    let trend = fbm(t * f1, 0.37, p1, seed ^ 5, 3, 0.55, 2.3) - 0.5;
    let step = value(t * f2, 0.61, p2, seed ^ 3) - 0.5;
    t + irr * (3.0 * trend + 0.9 * step)
}

/// Sparse features ("bombing") on a 1D lattice along x, one cell per unit, periodic with `per`:
/// the cells around `x` (previous, own, next) whose hash passes `chance`, as
/// (cell index, unwrapped, and a hash for the feature's own random draws).
pub fn sparse_cells(x: f32, per: i32, seed: u32, chance: f32) -> impl Iterator<Item = (i32, u32)> {
    let ci = x.floor() as i32;
    (ci - 1..=ci + 1).filter_map(move |i| {
        let w = if per > 0 { i.rem_euclid(per) } else { i };
        let h = hash_u32((w as u32).wrapping_mul(0x9E37_79B1) ^ seed ^ 0x4B07);
        (u01(h) < chance).then_some((i, h))
    })
}

/// Nearest spot of [`scatter`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    /// Distance to the spot centre over its radius (< 1 inside; 9 when no spot is near).
    pub d: f32,
    /// Random id 0..1 of the spot.
    pub id: f32,
    /// Spot centre (in x, y units, unwrapped).
    pub cx: f32,
    pub cy: f32,
    /// Radius (x, y units) and random angle 0..1 (turns) of the spot.
    pub r: f32,
    pub turn: f32,
}

/// Sparse random spots ("bombing"): each unit cell holds a spot with probability `chance`, of
/// radius `size * (0.6..1.4)` (size <= 0.5 cell), placed so that it stays inside its cell;
/// returns the nearest one relative to its radius. Periodic with `per`.
pub fn scatter(x: f32, y: f32, per: [i32; 2], seed: u32, chance: f32, size: f32) -> Spot {
    scatter_n(x, y, per, seed, chance, size, [1.0, 0.0, 0.0, 1.0])
}

/// [`scatter`] with `n` candidate spots per cell, sizes up to 2 cells (centres anywhere in
/// their cell above 0.5, searched as far as the largest spot reaches) and `cluster` 0..1
/// gathering the spots in patches (a smooth noise of the cell scales their chance).
/// A spot is an ellipse `aspect` wide across its length, turned by up
/// to `spin` turns (`d` is measured in it). n = 1, size ≤ 0.5, cluster 0, aspect 1 gives exactly
/// [`scatter`]'s spots.
pub fn scatter_n(
    x: f32,
    y: f32,
    per: [i32; 2],
    seed: u32,
    chance: f32,
    size: f32,
    [n, cluster, spin, aspect]: [f32; 4],
) -> Spot {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let size = size.clamp(0.01, 2.0);
    let inside = size <= 0.5;
    // largest radius 1.4 × size: the cells whose spots can reach the point
    let reach = if inside {
        1
    } else {
        (1.4 * size).ceil() as i32 + 1
    };
    // patches: about 5 cells across, whole periods when tiled
    let cp = per.map(|p| {
        if p > 0 {
            ((p as f32 / 5.0).round() as i32).max(1)
        } else {
            0
        }
    });
    let cs = [0, 1].map(|i| {
        if per[i] > 0 {
            cp[i] as f32 / per[i] as f32
        } else {
            0.2
        }
    });
    let mut best = Spot {
        d: 9.0,
        ..Spot::default()
    };
    let mut rank = 0.0;
    for j in iy - reach..=iy + reach {
        for i in ix - reach..=ix + reach {
            let p = if cluster > 0.0 {
                let c = perlin(
                    (i as f32 + 0.5) * cs[0],
                    (j as f32 + 0.5) * cs[1],
                    cp,
                    seed ^ 0xC175,
                );
                let m = smoothstep(0.42, 0.58, c);
                chance * (1.0 - cluster + cluster * 2.0 * m)
            } else {
                chance
            };
            for k in 0..(n as u32).max(1) {
                let s = if k == 0 {
                    seed ^ 0x5CA7
                } else {
                    seed ^ 0x5CA7 ^ k.wrapping_mul(0x2F6B_1D35)
                };
                let h = h2(fold(i, per[0]), fold(j, per[1]), s);
                if u01(h) >= p {
                    continue;
                }
                let r = size * (0.6 + 0.8 * u01(hash_u32(h ^ 3)));
                let (cx, cy) = if inside {
                    (
                        i as f32 + r + (1.0 - 2.0 * r) * u01(hash_u32(h ^ 1)),
                        j as f32 + r + (1.0 - 2.0 * r) * u01(hash_u32(h ^ 2)),
                    )
                } else {
                    (
                        i as f32 + u01(hash_u32(h ^ 1)),
                        j as f32 + u01(hash_u32(h ^ 2)),
                    )
                };
                let turn = u01(hash_u32(h ^ 5));
                let d = if aspect < 1.0 {
                    let (sn, cs) = (std::f32::consts::TAU * spin * turn).sin_cos();
                    let (dx, dy) = (x - cx, y - cy);
                    (cs * dx + sn * dy).hypot((cs * dy - sn * dx) / aspect.max(0.05)) / r
                } else {
                    (x - cx).hypot(y - cy) / r
                };
                // overlapping spots stack: the covering one on top wins, so stamps drawn
                // within their radius stay whole
                let top = u01(hash_u32(h ^ 6));
                let wins = if d < 1.0 {
                    best.d >= 1.0 || top > rank
                } else {
                    best.d >= 1.0 && d < best.d
                };
                if wins {
                    rank = top;
                    best = Spot {
                        d,
                        id: u01(hash_u32(h ^ 4)),
                        cx,
                        cy,
                        r,
                        turn,
                    };
                }
            }
        }
    }
    best
}

/// Value noise (quintic interpolation), output in [0, 1].
pub fn value(x: f32, y: f32, per: [i32; 2], seed: u32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let ix = x0 as i32;
    let iy = y0 as i32;
    let ix0 = fold(ix, per[0]);
    let ix1 = fold(ix.wrapping_add(1), per[0]);
    let r0 = row_hash(fold(iy, per[1]), seed);
    let r1 = row_hash(fold(iy.wrapping_add(1), per[1]), seed);
    let a = u01(col_hash(ix0, r0));
    let b = u01(col_hash(ix1, r0));
    let c = u01(col_hash(ix0, r1));
    let d = u01(col_hash(ix1, r1));
    let u = fade(fx);
    let v = fade(fy);
    let top = a + (b - a) * u;
    let bot = c + (d - c) * u;
    (top + (bot - top) * v).clamp(0.0, 1.0)
}

/// Gradient (Perlin) noise, output in [0, 1] centered on 0.5, std dev ~0.15-0.2.
pub fn perlin(x: f32, y: f32, per: [i32; 2], seed: u32) -> f32 {
    (0.5 + perlin_s(x, y, per, seed) * PERLIN_SCALE).clamp(0.0, 1.0)
}

/// Perlin fBm. Octave i: frequency ~ lac^i, amplitude gain^i.
/// If per > 0, each octave has integer period round(per * lac^i) and its coordinates
/// are multiplied by round(per*lac^i)/per (per axis), to stay exactly periodic.
/// Output in [0, 1], centered on 0.5, renormalized to a std dev of ~0.17 regardless of
/// octave count (usable contrast as is), clamped to [0, 1].
pub fn fbm(x: f32, y: f32, per: [i32; 2], seed: u32, oct: u32, gain: f32, lac: f32) -> f32 {
    fbm_of(oct, gain, lac, |i, freq| {
        let (p, sx, sy) = octave(per, freq);
        let o = i as f32;
        perlin_s(
            x * sx + o * OCT_OFF_X,
            y * sy + o * OCT_OFF_Y,
            p,
            seed.wrapping_add(i.wrapping_mul(0x9E37_79B9)),
        )
    })
}

/// [`fbm`] of a 3D point (no tiling): solid noise for mesh positions.
pub fn fbm3(p: [f32; 3], seed: u32, oct: u32, gain: f32, lac: f32) -> f32 {
    fbm_of(oct, gain, lac, |i, f| oct3(p, i, f, seed))
}

/// Signed 3D Perlin of octave `i` at frequency `f`.
fn oct3(p: [f32; 3], i: u32, f: f32, seed: u32) -> f32 {
    let o = i as f32;
    perlin3_s(
        [
            p[0] * f + o * OCT_OFF_X,
            p[1] * f + o * OCT_OFF_Y,
            p[2] * f + o * 0.3,
        ],
        seed.wrapping_add(i.wrapping_mul(0x9E37_79B9)),
    )
}

/// Octave sum of a signed noise `s(octave, frequency)`, normalised like [`fbm`].
#[inline(always)]
fn fbm_of(oct: u32, gain: f32, lac: f32, mut s: impl FnMut(u32, f32) -> f32) -> f32 {
    if oct == 0 {
        return 0.5;
    }
    let mut sum = 0.0f32;
    let mut norm2 = 0.0f32;
    let mut amp = 1.0f32;
    let mut freq = 1.0f32;
    for i in 0..oct {
        sum += s(i, freq) * amp;
        norm2 += amp * amp;
        amp *= gain;
        freq *= lac;
    }
    (0.5 + sum * FBM_NORM / norm2.max(1e-12).sqrt()).clamp(0.0, 1.0)
}

/// Ridged fBm (ridges: 1 - |signed perlin|, squared, weighted). Output [0, 1],
/// high values = thin ridges. Same periodicity rule as fbm.
pub fn ridged(x: f32, y: f32, per: [i32; 2], seed: u32, oct: u32, gain: f32, lac: f32) -> f32 {
    ridged_of(oct, gain, lac, |i, freq| {
        let (p, sx, sy) = octave(per, freq);
        let o = i as f32;
        perlin_s(
            x * sx + o * OCT_OFF_X,
            y * sy + o * OCT_OFF_Y,
            p,
            seed.wrapping_add(i.wrapping_mul(0x9E37_79B9)),
        )
    })
}

/// [`ridged`] of a 3D point (no tiling).
pub fn ridged3(p: [f32; 3], seed: u32, oct: u32, gain: f32, lac: f32) -> f32 {
    ridged_of(oct, gain, lac, |i, f| oct3(p, i, f, seed))
}

#[inline(always)]
fn ridged_of(oct: u32, gain: f32, lac: f32, mut s: impl FnMut(u32, f32) -> f32) -> f32 {
    if oct == 0 {
        return 0.5;
    }
    let mut sum = 0.0f32;
    let mut norm2 = 0.0f32;
    let mut amp = 1.0f32;
    let mut freq = 1.0f32;
    let mut weight = 1.0f32;
    let mut prev_amp = 0.0f32;
    for i in 0..oct {
        let s = s(i, freq);
        // Ridge: 1 - |n| with n in [-1, 1], squared.
        let mut n = 1.0 - (s * std::f32::consts::SQRT_2).abs().min(1.0);
        n *= n;
        // Musgrave-style weighting: detail only appears near the previous octave's ridges.
        let (mean, var) = if i == 0 {
            (RIDGE_M0, 1.0)
        } else {
            (RIDGE_M1, RIDGE_VR)
        };
        sum += (n * weight - mean) * amp;
        // Own variance + covariance with the previous octave (introduced by the weighting).
        norm2 += amp * amp * var + 2.0 * prev_amp * amp * RIDGE_COV;
        weight = (n * 2.0).min(1.0);
        prev_amp = amp;
        amp *= gain;
        freq *= lac;
    }
    (0.5 + sum * RIDGE_NORM / norm2.max(1e-12).sqrt()).clamp(0.0, 1.0)
}

/// Voronoi result (distances in cell units).
#[derive(Clone, Copy, Debug, Default)]
pub struct Vor {
    pub f1: f32,   // distance to the nearest point
    pub f2: f32,   // distance to the 2nd point
    pub edge: f32, // TRUE distance to the cell border (two-pass IQ method), 0 on the border
    pub id: f32,   // random cell id in [0,1) (indices wrapped by per)
    pub cx: f32,   // cell center (feature point), same coordinates as x,y
    pub cy: f32,
    pub vtx: f32, // distance to the nearest corner of the cell (where three cells meet)
}

/// Voronoi/Worley. jitter in [0,1]: 0 = regular grid, 1 = fully random.
pub fn voronoi(x: f32, y: f32, per: [i32; 2], seed: u32, jitter: f32) -> Vor {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let ix = x0 as i32;
    let iy = y0 as i32;
    let jit = jitter.clamp(0.0, 1.0);

    // Pass 1: nearest point (3x3).
    let mut d1 = f32::MAX;
    let mut d2 = f32::MAX;
    let mut bi = 0i32;
    let mut bj = 0i32;
    let mut mrx = 0.0f32;
    let mut mry = 0.0f32;
    let mut bh = 0u32;
    for j in -1i32..=1 {
        let rh = row_hash(fold(iy.wrapping_add(j), per[1]), seed);
        for i in -1i32..=1 {
            let h = col_hash(fold(ix.wrapping_add(i), per[0]), rh);
            let rx = i as f32 + 0.5 + jit * (u01(h) - 0.5) - fx;
            let ry = j as f32 + 0.5 + jit * (u01(hash_u32(h)) - 0.5) - fy;
            let d = rx * rx + ry * ry;
            if d < d1 {
                d2 = d1;
                d1 = d;
                bi = i;
                bj = j;
                mrx = rx;
                mry = ry;
                bh = h;
            } else if d < d2 {
                d2 = d;
            }
        }
    }

    // Pass 2: true distance to the border (5x5 around the winning cell).
    let cix = ix.wrapping_add(bi);
    let ciy = iy.wrapping_add(bj);
    let mut edge = f32::MAX;
    // the cell as a polygon around the point (origin), clipped by each neighbour's bisector
    let mut poly = Poly::square(4.0);
    for j in -2i32..=2 {
        let rh = row_hash(fold(ciy.wrapping_add(j), per[1]), seed);
        for i in -2i32..=2 {
            if i == 0 && j == 0 {
                continue;
            }
            let h = col_hash(fold(cix.wrapping_add(i), per[0]), rh);
            let rx = (bi + i) as f32 + 0.5 + jit * (u01(h) - 0.5) - fx;
            let ry = (bj + j) as f32 + 0.5 + jit * (u01(hash_u32(h)) - 0.5) - fy;
            let dx = rx - mrx;
            let dy = ry - mry;
            let l2 = dx * dx + dy * dy;
            if l2 > 1e-12 {
                let c = 0.5 * ((mrx + rx) * dx + (mry + ry) * dy);
                let e = c / l2.sqrt();
                if e < edge {
                    edge = e;
                }
                if e < 2.0 {
                    poly = poly.clip(dx, dy, c);
                }
            }
        }
    }

    Vor {
        f1: d1.sqrt(),
        f2: d2.sqrt(),
        edge: edge.max(0.0),
        id: u01(hash_u32(bh ^ 0x68E3_1DA4)),
        cx: x + mrx,
        cy: y + mry,
        vtx: poly.v[..poly.n]
            .iter()
            .map(|q| q[0].hypot(q[1]))
            .fold(f32::MAX, f32::min),
    }
}

/// 3D Voronoi (cells of jittered points of the unit lattice): `f1`, `f2`, `edge` (distance to
/// the nearest bisector plane, 0 on the border), `id`; `cx, cy` = the winning point's x, y and
/// `vtx` = 0 (no corner distance in 3D). Not periodic.
pub fn voronoi3(p: [f32; 3], seed: u32, jitter: f32) -> Vor {
    let i0 = p.map(|v| v.floor());
    let f = [p[0] - i0[0], p[1] - i0[1], p[2] - i0[2]];
    let ii = i0.map(|v| v as i32);
    let jit = jitter.clamp(0.0, 1.0);
    let point = |c: [i32; 3]| -> ([f32; 3], u32) {
        let h = h3(ii[0] + c[0], ii[1] + c[1], ii[2] + c[2], seed);
        let (h1, h2) = (hash_u32(h), hash_u32(hash_u32(h)));
        (
            [
                c[0] as f32 + 0.5 + jit * (u01(h) - 0.5) - f[0],
                c[1] as f32 + 0.5 + jit * (u01(h1) - 0.5) - f[1],
                c[2] as f32 + 0.5 + jit * (u01(h2) - 0.5) - f[2],
            ],
            h,
        )
    };
    let (mut d1, mut d2, mut best, mut m, mut bh) =
        (f32::MAX, f32::MAX, [0i32; 3], [0.0f32; 3], 0u32);
    for c in cube(1) {
        let (r, h) = point(c);
        let d = r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
        if d < d1 {
            (d2, d1, best, m, bh) = (d1, d, c, r, h);
        } else if d < d2 {
            d2 = d;
        }
    }
    // the border: nearest bisector plane between the winner and its neighbours
    let mut edge = f32::MAX;
    for o in cube(2) {
        if o == [0, 0, 0] {
            continue;
        }
        let (r, _) = point([best[0] + o[0], best[1] + o[1], best[2] + o[2]]);
        let dl = [r[0] - m[0], r[1] - m[1], r[2] - m[2]];
        let l2 = dl[0] * dl[0] + dl[1] * dl[1] + dl[2] * dl[2];
        if l2 > 1e-12 {
            let c = 0.5 * ((m[0] + r[0]) * dl[0] + (m[1] + r[1]) * dl[1] + (m[2] + r[2]) * dl[2]);
            edge = edge.min(c / l2.sqrt());
        }
    }
    Vor {
        f1: d1.sqrt(),
        f2: d2.sqrt(),
        edge: edge.max(0.0),
        id: u01(hash_u32(bh ^ 0x68E3_1DA4)),
        cx: p[0] + m[0],
        cy: p[1] + m[1],
        vtx: 0.0,
    }
}

/// Offsets of the cube of half-side `r` around a lattice cell.
fn cube(r: i32) -> impl Iterator<Item = [i32; 3]> {
    (-r..=r).flat_map(move |k| (-r..=r).flat_map(move |j| (-r..=r).map(move |i| [i, j, k])))
}

/// Pebble grain of [`pebble`] (distances in cell units).
#[derive(Clone, Copy, Debug, Default)]
pub struct Pebble {
    /// Distance to the crease around the grain.
    pub edge: f32,
    pub id: f32,
    /// The grain's size draw, 0 (small) .. 1 (large).
    pub size: f32,
    pub cx: f32,
    pub cy: f32,
}

/// Irregular grains of varied sizes (pebbled leather, cobbles, cell clusters): a power
/// diagram, each jittered point weighted by a random size so large grains crowd small ones.
/// `vary` 0 gives plain Voronoi cells. Creases stay straight, so `edge` is exact.
pub fn pebble(x: f32, y: f32, per: [i32; 2], seed: u32, vary: f32) -> Pebble {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let vary = vary.clamp(0.0, 1.0);
    // point (relative to x), its power weight and hash, for a cell offset
    let site = |i: i32, j: i32| {
        let rh = row_hash(fold(iy.wrapping_add(j), per[1]), seed);
        let h = col_hash(fold(ix.wrapping_add(i), per[0]), rh);
        let rx = i as f32 + 0.5 + 0.9 * (u01(h) - 0.5) - fx;
        let ry = j as f32 + 0.5 + 0.9 * (u01(hash_u32(h)) - 0.5) - fy;
        let sz = u01(hash_u32(h ^ 0x5EB1_7A3D));
        (rx, ry, vary * 0.45 * sz, h, sz)
    };
    let mut best = (f32::MAX, 0i32, 0i32);
    for j in -2i32..=2 {
        for i in -2i32..=2 {
            let (rx, ry, w, _, _) = site(i, j);
            let pw = rx * rx + ry * ry - w;
            if pw < best.0 {
                best = (pw, i, j);
            }
        }
    }
    let (mx, my, mw, mh, msz) = site(best.1, best.2);
    let mut edge = f32::MAX;
    for j in -2i32..=2 {
        for i in -2i32..=2 {
            if (i, j) == (best.1, best.2) {
                continue;
            }
            let (rx, ry, w, _, _) = site(i, j);
            let (dx, dy) = (rx - mx, ry - my);
            let l = (dx * dx + dy * dy).sqrt();
            if l > 1e-6 {
                // distance from x (the origin) to the power bisector of the two points
                let e = ((rx * rx + ry * ry - w) - (mx * mx + my * my - mw)) / (2.0 * l);
                edge = edge.min(e);
            }
        }
    }
    Pebble {
        edge: edge.max(0.0),
        id: u01(hash_u32(mh ^ 0x68E3_1DA4)),
        size: msz,
        cx: x + mx,
        cy: y + my,
    }
}

/// Crease network of [`creases`] (distances in cell units of the first level).
#[derive(Clone, Copy, Debug, Default)]
pub struct Crease {
    /// 1 on the plateaus, down to 0 at the bottom of the deepest crease.
    pub h: f32,
    /// Crease strength 0..1 (every level, finer ones fainter).
    pub line: f32,
    /// Distance to the nearest first-level crease.
    pub edge: f32,
    /// Random 0..1 per first-level cell.
    pub id: f32,
}

/// Parameters of [`creases`].
#[derive(Clone, Copy, Debug)]
pub struct CreaseP {
    /// Nested levels, each twice finer (1..6).
    pub levels: u32,
    /// Half-width of a crease, in cells of its level.
    pub width: f32,
    /// Strength of each finer level relative to the previous one.
    pub fade: f32,
    /// How far crease lines wander, in cells (0: straight Voronoi edges).
    pub wiggle: f32,
    /// Share of the crease length faded out (0: closed network).
    pub breaks: f32,
    /// Extra shoulder of the cells in `h`, in cells: 0 flat plateaus, 0.3 puffy cushions.
    pub round: f32,
}

/// Network of fine creases between flat plateaus, cells subdivided by fainter, finer
/// creases (grain leather, skin, dried mud, crackle glaze): `levels` warped Voronoi edge
/// sets, each twice finer, of varying width, partly broken. Exactly periodic for `per`.
pub fn creases(x: f32, y: f32, per: [i32; 2], seed: u32, k: CreaseP) -> Crease {
    let mut out = Crease {
        h: 1.0,
        ..Crease::default()
    };
    let (mut amp, mut m) = (1.0f32, 1i32);
    for l in 0..k.levels.clamp(1, 6) {
        let s = seed.wrapping_add(l.wrapping_mul(0x9E37_79B9));
        let (px, py) = (x * m as f32, y * m as f32);
        let pk = per.map(|v| v * m);
        let pn = |f: i32, t: u32| perlin(px * f as f32, py * f as f32, pk.map(|v| v * f), s ^ t);
        // wander: a periodic displacement two lobes per cell
        let dx = (pn(2, 0x51A7) - 0.5) * 2.0 * k.wiggle;
        let dy = (pn(2, 0x2C4F) - 0.5) * 2.0 * k.wiggle;
        let v = voronoi(px + dx, py + dy, pk, s, 1.0);
        let w = (k.width * (0.55 + 0.9 * pn(3, 0x7E11))).max(1e-4);
        let keep = if k.breaks > 0.0 {
            let b = k.breaks.min(1.0);
            let t = pn(2, 0x0B5E);
            ((t - (b - 0.5) * 0.6 - 0.32) / 0.12).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let t = (v.edge / w).min(1.0);
        // sharp at the bottom, easing into the plateau: puffy cells
        let line = (1.0 - t) * (1.0 - t) * amp * keep;
        out.line = out.line.max(line);
        let r = (v.edge / (w + k.round)).min(1.0);
        out.h = out.h.min(1.0 - (1.0 - r) * (1.0 - r) * amp * keep);
        if l == 0 {
            out.edge = v.edge;
            out.id = v.id;
        }
        amp *= k.fade;
        m *= 2;
    }
    out
}

/// Parameters of [`strata`].
#[derive(Clone, Copy, Debug)]
pub struct StrataP {
    /// Unevenness of the layer thickness (0: all one unit).
    pub irr: f32,
    /// How far layers bend, in layers.
    pub warp: f32,
    /// Ledge pieces per x unit (0: unbroken ledges): each piece is shifted, chipped off.
    pub chips: f32,
    /// How far a chip shifts its ledge, in layers.
    pub shift: f32,
    /// Tilt of each plate (0: flat terraces, 1: a full ramp from ledge to ledge).
    pub dip: f32,
    /// Half-width of the crack under a ledge, in layers.
    pub width: f32,
    /// Nested levels, each twice finer (1..4).
    pub levels: u32,
    /// Strength of each finer level relative to the previous one.
    pub fade: f32,
}

/// Value of [`strata`] at a point.
#[derive(Clone, Copy, Debug, Default)]
pub struct Strata {
    /// Height 0..1: stepped plates.
    pub h: f32,
    /// Crack under the ledges and at chip ends, 0..1.
    pub line: f32,
    /// Random 0..1 per first-level flake (layer and chip).
    pub id: f32,
    /// Position 0..1 across the first-level layer (0 at its ledge).
    pub t: f32,
    /// Random 0..1 per first-level chip.
    pub chip: f32,
}

/// Layered, flaking rock (schist, slate, shale, sandstone, eroded wood): a layer per y unit,
/// of uneven thickness, bent, each a tilted plate stepping down to the next; ledges broken
/// into chips shifted up or down, with dark cracks under the ledges; `levels` nested finer
/// sets of layers. Exactly periodic for `per`.
pub fn strata(x: f32, y: f32, per: [i32; 2], seed: u32, k: StrataP) -> Strata {
    let wrap = |i: i32, p: i32| if p > 0 { i.rem_euclid(p) } else { i };
    let mut out = Strata::default();
    let (mut amp, mut tot, mut m) = (1.0f32, 0.0f32, 1i32);
    let mut h = 0.0f32;
    for l in 0..k.levels.clamp(1, 4) {
        let s = seed.wrapping_add(l.wrapping_mul(0x9E37_79B9));
        let (px, py) = (x * m as f32, y * m as f32);
        let pk = per.map(|v| v * m);
        let pn = |fx: i32, fy: i32, t: u32| {
            perlin(px * fx as f32, py * fy as f32, [pk[0] * fx, pk[1] * fy], s ^ t)
        };
        // bend: slow along the layers, slower across
        let yb = py + (pn(1, 1, 0x3B1D) - 0.5) * 2.0 * k.warp + (pn(3, 1, 0x1F0A) - 0.5) * 0.6 * k.warp;
        let yy = irregular_p(yb, k.irr, s ^ 0x5EED, pk[1]);
        let l0 = yy.floor();
        // chips: pieces of each ledge along x, each shifting the layer boundary
        let (mut o, mut cid, mut cdx) = (0.0f32, 0u32, 1.0f32);
        if k.chips > 0.0 {
            let lh = row_hash(wrap(l0 as i32, pk[1]), s ^ 0xC41F);
            let cp = (pk[0] as f32 * k.chips).round() as i32;
            // ragged chip ends: the cut wanders across the layer
            let jag = (pn(1, 4, 0x2D93) - 0.5) * 1.2 + (pn(2, 9, 0x4AC3) - 0.5) * 0.5;
            let cx = irregular_p(px * k.chips + u01(lh) * 7.0 + jag, 0.6, lh, cp);
            let ci = cx.floor() as i32;
            cid = col_hash(wrap(ci, cp), lh);
            o = (u01(cid) - 0.5) * 2.0 * k.shift;
            let f = cx - cx.floor();
            cdx = f.min(1.0 - f) / k.chips; // to the chip end, in layers
        }
        let yc = yy - o;
        let li = yc.floor();
        let t = yc - li;
        let lid = row_hash(wrap(li as i32, pk[1]), s ^ 0x7A11);
        // plate: own level, tilted down away from its ledge
        let ph = (1.0 - k.dip) * (0.25 + 0.5 * u01(lid)) + k.dip * (1.0 - t);
        h += ph * amp;
        tot += amp;
        let w = (k.width * (0.6 + 0.8 * pn(2, 1, 0x6C0D))).max(1e-4);
        let near = (1.0 - (1.0 - t).min(t * 4.0) / w).max(0.0); // under the ledge, faint above it
        // the broken end of a chip, along the upper half of its plate
        let end = if k.shift > 0.0 && t < 0.5 { 0.5 * (1.0 - cdx / w).max(0.0) } else { 0.0 };
        out.line = out.line.max(near.max(end).powi(2) * amp);
        if l == 0 {
            // one value per flake: layer and chip
            out.id = if k.chips > 0.0 { u01(hash_u32(cid ^ lid)) } else { u01(lid) };
            out.t = t;
            out.chip = u01(cid);
        }
        amp *= k.fade;
        m *= 2;
    }
    out.h = (h / tot.max(1e-6)).clamp(0.0, 1.0);
    out
}

/// Parameters of [`rosettes`].
#[derive(Clone, Copy, Debug)]
pub struct RosP {
    /// Blobs around a rosette (3..8).
    pub n: f32,
    /// Ring radius, in cells.
    pub size: f32,
    /// Ring thickness, as a fraction of the radius.
    pub width: f32,
    /// Share of the ring left open between the blobs (0: a closed ring).
    pub open: f32,
    /// Spread of the centres (0: a square grid).
    pub jitter: f32,
    /// Solid dots inside each rosette (0..3, a jaguar's).
    pub dots: f32,
    /// Irregularity of the blobs and of the rings (0: regular).
    pub wobble: f32,
    /// Width of the border between `.patch`es, in cells.
    pub gap: f32,
    /// Size variation: per rosette, and over regions a few cells wide (0: all alike).
    pub vary: f32,
    /// Bend of the whole pattern, in cells (0: centres on a jittered grid).
    pub warp: f32,
    /// Share of cells that hold one solid spot instead of a rosette.
    pub solo: f32,
    /// Small solid spots between the rosettes, per cell (0..1, denser where rosettes are small).
    pub flecks: f32,
}

/// Value of [`rosettes`] at a point.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ros {
    /// The broken dark ring (0..1).
    pub ring: f32,
    /// Inside the ring (0..1): the paler or darker heart of a rosette, or a solid spot.
    pub inner: f32,
    /// Solid dark spots (0..1): dots inside rosettes, solo spots, flecks between them.
    pub spot: f32,
    /// Random value of the rosette (0..1).
    pub id: f32,
    /// Distance to the centre, in ring radii.
    pub d: f32,
    /// Centre of the nearest rosette, in the coordinate's units.
    pub cx: f32,
    pub cy: f32,
    /// The Voronoi cell shrunk by `gap`, rounded (0..1): giraffe patches.
    pub patch: f32,
}

/// Signed periodic noise at `freq` cycles per unit (rounded so that `per` stays a period).
#[inline(always)]
fn pnoise(x: f32, y: f32, per: [i32; 2], seed: u32, freq: f32) -> f32 {
    let (p, sx, sy) = octave(per, freq);
    perlin_s(x * sx, y * sy, p, seed)
}

/// Rosettes on jittered cells (leopard, jaguar, ocelot); `.inner` alone makes cheetah spots and
/// `.patch` giraffe patches. Each rosette is a ring of `n` crescents of its own size, turn and
/// squash; `warp` bends the rows, `vary` changes sizes by rosette and by region, `solo` and
/// `flecks` add solid spots. With a period (`per`) the pattern repeats exactly.
pub fn rosettes(x: f32, y: f32, per: [i32; 2], seed: u32, k: RosP) -> Ros {
    use std::f32::consts::TAU;
    // the whole pattern bends: rows of rosettes are never straight
    let (x, y) = if k.warp > 0.0 {
        (
            x + k.warp * pnoise(x, y, per, seed ^ 0x51ED_270B, 0.35),
            y + k.warp * pnoise(x, y, per, seed ^ 0x2C1B_3C6D, 0.35),
        )
    } else {
        (x, y)
    };
    let v = voronoi(x, y, per, seed, k.jitter);
    // the soft border of the masks, in ring radii
    const SOFT: f32 = 0.05;
    let smooth = |e: f32| smoothstep(0.0, 1.0, 0.5 - e / SOFT);
    let mut out = Ros {
        id: v.id,
        cx: v.cx,
        cy: v.cy,
        d: f32::MAX,
        patch: smoothstep(0.0, 1.0, (v.edge - k.gap * 0.5) / k.gap.max(1e-3) * 4.0),
        ..Ros::default()
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let jit = k.jitter.clamp(0.0, 1.0);
    let n = k.n.round().clamp(1.0, 12.0) as u32;
    let w = k.wobble.clamp(0.0, 1.0);
    let vary = k.vary.clamp(0.0, 1.0);
    // ragged blob edges: fine noise on the edge distance, in ring radii
    let rag = if w > 0.0 {
        w * 0.4 * pnoise(x, y, per, seed ^ 0x7F4A_7C15, 2.5)
    } else {
        0.0
    };
    let mut fleck = 0.0f32;
    // the rings can spill out of their cell: every neighbour draws its own
    for j in -1i32..=1 {
        let rh = row_hash(fold(iy.wrapping_add(j), per[1]), seed);
        for i in -1i32..=1 {
            let h = col_hash(fold(ix.wrapping_add(i), per[0]), rh);
            let ox = i as f32 + 0.5 + jit * (u01(h) - 0.5);
            let oy = j as f32 + 0.5 + jit * (u01(hash_u32(h)) - 0.5);
            let (dx, dy) = (fx - ox, fy - oy);
            let mut r = [h; 12];
            for q in 1..12 {
                r[q] = hash_u32(r[q - 1] ^ 0x5bd1_e995);
            }
            // regional size: a field a few cells wide, read at the centre (same for the whole rosette)
            let region = if vary > 0.0 {
                pnoise(x0 + ox, y0 + oy, per, seed ^ 0x1B87_3593, 0.25)
            } else {
                0.0
            };
            let rad = k.size
                * (1.0 + w * 0.35 * (u01(r[1]) - 0.5))
                * (1.0 + vary * (0.7 * (u01(r[8]) - 0.5) + 0.9 * region)).max(0.35);
            // small rosettes leave room: flecks are denser there
            let room = (1.0 - 1.5 * vary * region).clamp(0.3, 2.0);
            // flecks: small solid spots around the rosette, outside it
            let nf = (k.flecks.clamp(0.0, 1.0) * 4.0 * room + u01(r[9])) as u32;
            let mut hf = r[10];
            for _ in 0..nf.min(6) {
                hf = hash_u32(hf ^ 0x9e37_79b9);
                let (fa, fr) = (TAU * u01(hf), rad * (1.45 + 0.6 * u01(hash_u32(hf))));
                let sz = k.size * (0.11 + 0.1 * u01(hash_u32(hf ^ 3)));
                let (ex, ey) = (dx - fr * fa.cos(), dy - fr * fa.sin());
                // a little elongated, any direction
                let (sa, ca) = (TAU * u01(hash_u32(hf ^ 5))).sin_cos();
                let (a, b) = (ca * ex + sa * ey, (ca * ey - sa * ex) * 1.4);
                fleck = fleck.max(smooth((a.hypot(b) - sz) / sz.max(1e-4) * 0.5 + rag * 0.5));
            }
            // squash along a random direction, up to 1.3:1
            let (sa, ca) = (TAU * u01(r[2])).sin_cos();
            let sq = 1.0 + w * 0.3 * u01(r[3]);
            let (a, b) = (ca * dx + sa * dy, ca * dy - sa * dx);
            let (qa, qb) = (a * sq.sqrt(), b / sq.sqrt());
            let d = qa.hypot(qb) / rad.max(1e-4);
            if d > 2.0 {
                continue;
            }
            if d < out.d {
                out.d = d;
            }
            // a solo cell: one solid, irregular spot
            if u01(r[11]) < k.solo {
                let e = d - 0.55 - 0.15 * (3.0 * qb.atan2(qa) + TAU * u01(r[4])).sin() * w + rag;
                out.spot = out.spot.max(smooth(e));
                continue;
            }
            let th = qb.atan2(qa).rem_euclid(TAU);
            // the ring's radius wanders with the angle
            let ph = TAU * u01(r[4]);
            let rc = 1.0 + w * 0.12 * (3.0 * th + ph).sin();
            // inner heart: up to the ring's middle
            let inner = smooth(d - rc);
            // ring: n crescents, thick in their middle, thin at their tips
            let slot = TAU / n as f32;
            let t0 = (th + TAU * u01(r[5])) / slot;
            let s = t0.floor();
            let hs = hash_u32(r[6] ^ (s as u32).wrapping_mul(0x27d4_eb2d));
            let g = (k.open * (0.6 + 0.8 * u01(hs))).clamp(0.0, 0.95);
            let f = t0 - s;
            let blob = ((f - g * 0.5) / (1.0 - g)).clamp(0.0, 1.0);
            let prof = if k.open <= 0.0 {
                1.0
            } else {
                (std::f32::consts::PI * blob).sin().sqrt()
            };
            let half = 0.5 * k.width * (1.0 + w * 0.4 * (u01(hash_u32(hs)) - 0.5)) * prof;
            let ring = if half > 0.0 {
                smooth((d - rc).abs() - half + rag * half)
            } else {
                0.0
            };
            // dots inside
            let mut spot = 0.0f32;
            let mut hd = r[7];
            for _ in 0..k.dots.round().clamp(0.0, 3.0) as u32 {
                hd = hash_u32(hd ^ 0x9e37_79b9);
                let (ra, rr) = (TAU * u01(hd), 0.45 * rc * u01(hash_u32(hd)).sqrt());
                let sz = 0.12 + 0.08 * u01(hash_u32(hd ^ 1));
                let e = (qa / rad - rr * ra.cos()).hypot(qb / rad - rr * ra.sin()) - sz;
                spot = spot.max(smooth(e));
            }
            out.ring = out.ring.max(ring);
            out.inner = out.inner.max(inner);
            out.spot = out.spot.max(spot);
        }
    }
    if out.d == f32::MAX {
        out.d = 9.0;
    }
    // flecks stay off the rosettes
    out.spot = out.spot.max(fleck * smoothstep(1.25, 1.4, out.d));
    out
}

/// [`rosettes`] on a surface, from its 3D position `p` (in cells) and unit normal `nrm`: no
/// tile, no seam between faces. Centres sit on a jittered 3D lattice; the surface cuts each
/// rosette like a plane cuts a ball, so rosettes whose centre lies off the surface come out
/// smaller, and those it barely grazes become solid spots. The ring breaks into blobs where
/// a solid noise runs low (no angle, so no frame to seam). `.patch` is 0.
pub fn rosettes3(p: [f32; 3], nrm: [f32; 3], seed: u32, k: RosP) -> Ros {
    const SOFT: f32 = 0.05;
    let smooth = |e: f32| smoothstep(0.0, 1.0, 0.5 - e / SOFT);
    let sn = |q: [f32; 3], f: f32, s: u32| 2.0 * perlin3(q.map(|v| v * f), seed ^ s) - 1.0;
    let p = if k.warp > 0.0 {
        [0x51ED_270Bu32, 0x2C1B_3C6D, 0x6A09_E667]
            .map(|s| k.warp * sn(p, 0.35, s))
            .iter()
            .zip(p)
            .map(|(d, v)| v + d)
            .collect::<Vec<_>>()
    } else {
        p.to_vec()
    };
    let p = [p[0], p[1], p[2]];
    let w = k.wobble.clamp(0.0, 1.0);
    let vary = k.vary.clamp(0.0, 1.0);
    let rag = w * 0.25 * sn(p, 2.5, 0x7F4A_7C15);
    // a surface cuts the balls whose centre lies within a radius of it: about 1.9·size centres
    // per unit of area for each centre per cell. Enough centres per cell for about one rosette
    // per unit of area, scattered over the whole cell (a lattice-aligned face would otherwise
    // fall between the rows of centres and stay bare).
    let per_cell = (1.0 / (1.9 * k.size.max(0.05))).round().clamp(1.0, 4.0) as u32;
    let base = p.map(f32::floor);
    let ib = base.map(|v| v as i32);
    let mut out = Ros {
        d: f32::MAX,
        ..Ros::default()
    };
    let mut fleck = 0.0f32;
    let mut best = f32::MAX;
    for dz in -1i32..=1 {
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let h0 = h3(ib[0] + dx, ib[1] + dy, ib[2] + dz, seed);
                for s in 0..per_cell {
                    let h = if s == 0 {
                        h0
                    } else {
                        hash_u32(h0 ^ s.wrapping_mul(0x9E37_79B9))
                    };
                    let mut r = [h; 14];
                    for q in 1..14 {
                        r[q] = hash_u32(r[q - 1] ^ 0x5bd1_e995);
                    }
                    let c = [
                        base[0] + dx as f32 + u01(r[12]),
                        base[1] + dy as f32 + u01(r[13]),
                        base[2] + dz as f32 + u01(hash_u32(r[0] ^ 0x2545_F491)),
                    ];
                    let v = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
                    let region = if vary > 0.0 {
                        sn(c, 0.25, 0x1B87_3593)
                    } else {
                        0.0
                    };
                    let rad = k.size
                        * (1.0 + w * 0.35 * (u01(r[1]) - 0.5))
                        * (1.0 + vary * (0.7 * (u01(r[8]) - 0.5) + 0.9 * region)).max(0.35);
                    // flecks: small balls around the rosette, cut by the surface
                    let room = (1.0 - 1.5 * vary * region).clamp(0.3, 2.0);
                    let nf = (k.flecks.clamp(0.0, 1.0) * 6.0 * room + u01(r[9])) as u32;
                    let mut hf = r[10];
                    for _ in 0..nf.min(8) {
                        hf = hash_u32(hf ^ 0x9e37_79b9);
                        let dir = [hf, hash_u32(hf ^ 1), hash_u32(hf ^ 2)].map(|x| u01(x) - 0.5);
                        let l = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2])
                            .sqrt()
                            .max(1e-3);
                        let fr = rad * (1.45 + 0.6 * u01(hash_u32(hf ^ 4))) / l;
                        let sz = k.size * (0.11 + 0.1 * u01(hash_u32(hf ^ 3)));
                        let e = [0, 1, 2].map(|i| v[i] - dir[i] * fr);
                        let dd = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
                        fleck = fleck.max(smooth((dd - sz) / sz.max(1e-4) * 0.5 + rag * 0.5));
                    }
                    // the cut: depth of the centre under the tangent plane, in radii
                    let z = dot(v, nrm) / rad.max(1e-4);
                    if z.abs() >= 0.95 {
                        continue;
                    }
                    let vt = [0, 1, 2].map(|i| v[i] - z * rad * nrm[i]);
                    let rho = (1.0 - z * z).sqrt();
                    let d = dot(vt, vt).sqrt() / rad / rho;
                    if d > 2.0 {
                        continue;
                    }
                    if d < best {
                        best = d;
                        out.d = d;
                        out.id = u01(h);
                        out.cx = c[0];
                        out.cy = c[1];
                    }
                    // grazed (or a solo cell): one solid, irregular spot
                    if z.abs() > 0.7 || u01(r[11]) < k.solo {
                        out.spot = out.spot.max(smooth(d - 0.55 + rag));
                        continue;
                    }
                    let rc = 1.0 + w * 0.12 * sn(p, 1.0 / rad, 0x3C6E_F372);
                    let inner = smooth(d - rc);
                    // blobs: the ring stays where a solid noise is high; n blobs around
                    let f = k.n.clamp(1.0, 12.0) / (std::f32::consts::TAU * rad * rho);
                    // spread to about 0..1 (the noise's deviation is ~0.35)
                    let b = 0.5 + 1.4 * sn([p[0] + 17.0 * u01(r[5]), p[1], p[2]], f, 0x510E_527F);
                    let g = k.open.clamp(0.0, 0.95);
                    let prof = if g <= 0.0 {
                        1.0
                    } else {
                        ((b - g) / (1.0 - g)).clamp(0.0, 1.0).sqrt()
                    };
                    let half = 0.5 * k.width * (1.0 + w * 0.4 * (u01(r[6]) - 0.5)) * prof;
                    let ring = if half > 0.0 {
                        smooth((d - rc).abs() - half + rag * half)
                    } else {
                        0.0
                    };
                    // dots inside: small balls near the centre
                    let mut spot = 0.0f32;
                    let mut hd = r[7];
                    for _ in 0..k.dots.round().clamp(0.0, 3.0) as u32 {
                        hd = hash_u32(hd ^ 0x9e37_79b9);
                        let o = [hd, hash_u32(hd ^ 1), hash_u32(hd ^ 2)]
                            .map(|x| (u01(x) - 0.5) * 0.8 * rad);
                        let e = [0, 1, 2].map(|i| v[i] - o[i]);
                        let sz = rad * (0.12 + 0.08 * u01(hash_u32(hd ^ 3)));
                        spot = spot.max(smooth((dot(e, e).sqrt() - sz) / rad));
                    }
                    out.ring = out.ring.max(ring);
                    out.inner = out.inner.max(inner);
                    out.spot = out.spot.max(spot);
                }
            }
        }
    }
    if out.d == f32::MAX {
        out.d = 9.0;
    }
    out.spot = out.spot.max(fleck * smoothstep(1.25, 1.4, out.d));
    out
}

/// A small convex polygon (a Voronoi cell), on the stack.
#[derive(Clone, Copy)]
struct Poly {
    v: [[f32; 2]; 32],
    n: usize,
}

impl Poly {
    fn square(r: f32) -> Poly {
        let mut v = [[0.0; 2]; 32];
        v[..4].copy_from_slice(&[[-r, -r], [r, -r], [r, r], [-r, r]]);
        Poly { v, n: 4 }
    }

    /// The part where `x*dx + y*dy <= c`.
    fn clip(&self, dx: f32, dy: f32, c: f32) -> Poly {
        let mut out = Poly {
            v: [[0.0; 2]; 32],
            n: 0,
        };
        let side = |q: [f32; 2]| q[0] * dx + q[1] * dy - c;
        for k in 0..self.n {
            let (a, b) = (self.v[k], self.v[(k + 1) % self.n]);
            let (sa, sb) = (side(a), side(b));
            if sa <= 0.0 && out.n < 32 {
                out.v[out.n] = a;
                out.n += 1;
            }
            if (sa <= 0.0) != (sb <= 0.0) && out.n < 32 {
                let t = sa / (sa - sb);
                out.v[out.n] = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
                out.n += 1;
            }
        }
        out
    }
}

/// Ordered-dither threshold of pixel (px, py): the 8×8 Bayer matrix, (rank + 0.5) / 64.
pub fn bayer(px: u32, py: u32) -> f32 {
    // rank = bit-reversed interleave of x ^ y and y (3 bits each)
    let (x, y) = (px & 7, py & 7);
    let v = x ^ y;
    let mut r = 0;
    for b in 0..3 {
        r |= ((v >> b) & 1) << (5 - 2 * b);
        r |= ((y >> b) & 1) << (4 - 2 * b);
    }
    (r as f32 + 0.5) / 64.0
}

pub fn gauss(px: u32, py: u32, seed: u32) -> f32 {
    let h1 = hash_u32(px.wrapping_mul(0x9E37_79B1) ^ hash_u32(py ^ seed.wrapping_mul(0x85EB_CA6B)));
    let h2 = hash_u32(h1 ^ 0xB529_7A4D);
    // u1 in (0, 1] so the logarithm stays finite.
    let u1 = ((h1 >> 8) + 1) as f32 * (1.0 / 16_777_216.0);
    let u2 = u01(h2);
    (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
}

/// Result of a brick / tile pattern.
#[derive(Clone, Copy, Debug, Default)]
pub struct Brk {
    pub mask: f32, // 1 on the brick, 0 in the joint, ramp of width `bevel` in between
    pub id: f32,   // random per brick in [0,1) (indices wrapped by per)
    pub edge: f32, // distance to the brick border (x,y units), 0 at the border, never negative
    pub lx: f32,   // local coordinates in the brick, [0,1]
    pub ly: f32,
    pub col: f32, // column (after offset) and row index
    pub row: f32,
}

/// Bond parameters. All in (x, y) units.
#[derive(Clone, Copy, Debug)]
pub struct BrkP {
    pub w: f32,        // brick width
    pub h: f32,        // row height
    pub mortar: f32,   // total joint width
    pub offset: f32,   // offset between rows, as a fraction of w (0.5 = classic running bond)
    pub jitter: f32,   // 0..1: randomly shifts each vertical joint (± 0.4*w*jitter max)
    pub bevel: f32,    // mask ramp width after the joint
    pub per: [i32; 2], // columns / rows per period (0 = no wrapping)
    pub seed: u32,
}

/// Brick bond. Row r = floor(y/h). Row offset = fract(r*offset)*w.
/// With jitter, vertical joint k of row r is shifted by
/// 0.4*jitter*w*(u01(h2(k mod per_x, r mod per_y, seed)) - 0.5)*2, which stays periodic.
/// edge = min(distance to vertical joints, distance to horizontal joints);
/// mask = smoothstep(mortar/2, mortar/2 + bevel, edge) (if bevel = 0: hard step).
pub fn bricks(x: f32, y: f32, p: &BrkP) -> Brk {
    let w = p.w.max(1e-6);
    let h = p.h.max(1e-6);
    let v = y / h;
    let r0 = v.floor();
    let r = r0 as i32;
    // Row wrapped BEFORE computing the offset: guarantees exact periodicity in y.
    let rf = fold(r, p.per[1]);
    let shift = {
        let s = rf as f32 * p.offset;
        s - s.floor()
    };
    let u = x / w - shift;
    let k0 = u.floor();
    let mut k = k0 as i32;
    let fu = u - k0; // position in [0,1) relative to nominal joint k
    let jit = 0.8 * p.jitter.clamp(0.0, 1.0);
    let rh = row_hash(rf, p.seed);
    let joint = |kk: i32| -> f32 {
        if jit > 0.0 {
            jit * (u01(col_hash(fold(kk, p.per[0]), rh)) - 0.5)
        } else {
            0.0
        }
    };
    // Actual left/right joints, relative to integer index k0 (keeps precision far from the origin).
    // A joint can move by ±0.4 w: the actual brick is k-1, k or k+1.
    let mut left = joint(k);
    let mut right;
    if fu < left {
        right = left;
        k = k.wrapping_sub(1);
        left = joint(k) - 1.0;
    } else {
        right = 1.0 + joint(k.wrapping_add(1));
        if fu >= right {
            left = right;
            k = k.wrapping_add(1);
            right = 2.0 + joint(k.wrapping_add(1));
        }
    }
    let bw = (right - left).max(1e-6);
    let dl = fu - left;
    let dr = right - fu;
    let ly = v - r0;
    let ev = dl.min(dr) * w;
    let eh = ly.min(1.0 - ly) * h;
    let edge = ev.min(eh).max(0.0);
    let half = 0.5 * p.mortar;
    let mask = if p.bevel > 0.0 {
        smoothstep(half, half + p.bevel, edge)
    } else if edge >= half {
        1.0
    } else {
        0.0
    };
    let kf = fold(k, p.per[0]);
    Brk {
        mask,
        id: u01(hash_u32(col_hash(kf, rh) ^ 0x3C6E_F372)),
        edge,
        lx: (dl / bw).clamp(0.0, 1.0),
        ly: ly.clamp(0.0, 1.0),
        col: kf as f32,
        row: rf as f32,
    }
}

/// Stripes: 1 in the stripe, 0 elsewhere, over fract(x); width `width` (0..1), soft transitions `soft`.
pub fn stripes(x: f32, width: f32, soft: f32) -> f32 {
    let f = x - x.floor();
    let half = 0.5 * width.clamp(0.0, 1.0);
    // (Periodic) distance to the stripe center, placed on [0, width).
    let d = (f - half).abs();
    let d = d.min(1.0 - d);
    if soft > 0.0 {
        1.0 - smoothstep(half - 0.5 * soft, half + 0.5 * soft, d)
    } else if d <= half {
        1.0
    } else {
        0.0
    }
}

/// Gradient of a 1-channel `res`×`res` image in units per uv (`scale` = pixels per uv):
/// central differences, one-sided at the borders unless `tile` wraps. 2 channels (d/du, d/dv).
pub fn gradient(data: &[f32], res: usize, scale: f32, tile: [bool; 2]) -> Vec<f32> {
    let n = res as i64;
    let at = |x: i64, y: i64| data[(y * n + x) as usize];
    let mut out = vec![0.0; res * res * 2];
    for y in 0..n {
        for x in 0..n {
            // one axis at a time: dx along u (wraps with tile[0]), dy along v (tile[1])
            let d = |dx: i64, dy: i64| {
                let t = if dx != 0 { tile[0] } else { tile[1] };
                let (mut x0, mut y0, mut x1, mut y1) = (x - dx, y - dy, x + dx, y + dy);
                if t {
                    (x0, y0, x1, y1) = (
                        x0.rem_euclid(n),
                        y0.rem_euclid(n),
                        x1.rem_euclid(n),
                        y1.rem_euclid(n),
                    );
                } else {
                    (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(n - 1), y1.min(n - 1));
                }
                let steps = if t { 2 } else { (x1 - x0 + y1 - y0).max(1) };
                (at(x1, y1) - at(x0, y0)) * scale / steps as f32
            };
            let i = ((y * n + x) * 2) as usize;
            out[i] = d(1, 0);
            out[i + 1] = d(0, 1);
        }
    }
    out
}

/// Signed distance (uv units, negative inside) from each pixel of a 1-channel `res`×`res`
/// mask to the border of its inside (> 0.5): exact Euclidean distance transform between pixel
/// centres (Felzenszwalb & Huttenlocher), less half a pixel. `tile` wraps the distances.
pub fn distance(data: &[f32], res: usize, tile: [bool; 2]) -> Vec<f32> {
    let n = res * res;
    let inside: Vec<bool> = data[..n].iter().map(|&v| v > 0.5).collect();
    let to_in = edt(&inside, res, tile, true);
    let to_out = edt(&inside, res, tile, false);
    let far = (2 * res * res) as f32;
    (0..n)
        .map(|i| {
            let (a, b) = (to_in[i], to_out[i]);
            let px = if inside[i] {
                if b >= far {
                    -(res as f32)
                } else {
                    -(b.sqrt() - 0.5)
                }
            } else if a >= far {
                res as f32
            } else {
                a.sqrt() - 0.5
            };
            px / res as f32
        })
        .collect()
}

/// Squared distance (pixels) to the nearest pixel whose `inside` equals `target`.
fn edt(inside: &[bool], res: usize, tile: [bool; 2], target: bool) -> Vec<f32> {
    let far = (2 * res * res) as f32;
    let f: Vec<f32> = inside
        .iter()
        .map(|&v| if v == target { 0.0 } else { far })
        .collect();
    // a wrapped line is laid out three times and the middle copy kept
    let line = |src: &[f32], tile: bool| -> Vec<f32> {
        if tile {
            let ext: Vec<f32> = src.iter().chain(src).chain(src).copied().collect();
            edt_1d(&ext)[res..2 * res].to_vec()
        } else {
            edt_1d(src)
        }
    };
    let rows: Vec<f32> =
        crate::par::map(res, |y| line(&f[y * res..(y + 1) * res], tile[0])).concat();
    let cols: Vec<Vec<f32>> = crate::par::map(res, |x| {
        line(
            &(0..res).map(|y| rows[y * res + x]).collect::<Vec<_>>(),
            tile[1],
        )
    });
    let mut out = vec![0.0; res * res];
    for (x, c) in cols.iter().enumerate() {
        for (y, &v) in c.iter().enumerate() {
            out[y * res + x] = v;
        }
    }
    out
}

/// 1D squared distance transform: min over q of (p - q)² + f(q) (lower envelope of parabolas).
fn edt_1d(f: &[f32]) -> Vec<f32> {
    // f64: the squares of a tiled line (3 × 8192 px) exceed f32's exact integers
    let n = f.len();
    let g = |i: usize| f[i] as f64 + (i * i) as f64;
    let mut v = vec![0usize; n];
    let mut z = vec![0.0f64; n + 1];
    let mut k = 0usize;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        loop {
            let p = v[k];
            let s = (g(q) - g(p)) / (2.0 * (q - p) as f64);
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f64::INFINITY;
                break;
            }
        }
    }
    k = 0;
    (0..n)
        .map(|q| {
            while z[k + 1] < q as f64 {
                k += 1;
            }
            ((q as f64 - v[k] as f64).powi(2) + f[v[k]] as f64) as f32
        })
        .collect()
}

/// Separable in-place Gaussian blur of a `res`x`res` image with `ch` interleaved channels.
/// sigma in pixels. tile=true: wrapped edges, otherwise clamp. Approximated by 3 successive
/// box blurs (O(n) sliding window). Rows run in parallel.
pub fn blur(data: &mut [f32], res: usize, ch: usize, sigma: f32, tile: [bool; 2]) {
    if res == 0 || ch == 0 || sigma.is_nan() || sigma <= 0.0 {
        return;
    }
    let n = res * res * ch;
    assert!(data.len() >= n, "blur: buffer too small");
    let data = &mut data[..n];
    // a box wider than the image changes nothing more (and would cost O(radius) per row)
    let radii = box_radii(sigma.min(res as f32 * 2.0)).map(|r| r.min(res));
    if radii.iter().all(|&r| r == 0) {
        return;
    }
    let stride = res * ch;

    let rows = |buf: &mut [f32], tile: bool| {
        crate::par::rows(buf, stride, |_, row| {
            let mut pad = Vec::new();
            for &r in &radii {
                if r > 0 {
                    box_pass(row, &mut pad, res, ch, r, tile);
                }
            }
        });
    };

    // Rows (along u), then columns (along v).
    rows(data, tile[0]);

    // Columns: transpose, blur rows, transpose back.
    let mut tmp = vec![0.0f32; n];
    transpose(data, &mut tmp, res, ch);
    rows(&mut tmp, tile[1]);
    transpose(&tmp, data, res, ch);
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Signed Perlin: max amplitude sqrt(2)/2, multiplied by PERLIN_SCALE to fit in ±0.5.
const PERLIN_SCALE: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// fBm renormalization constant (measured: output std dev ~0.17).
const FBM_NORM: f32 = 0.80;
/// Brings the 3D Perlin's standard deviation to the 2D one's (see tests::perlin3_spread).
const PERLIN3_K: f32 = 0.80;
/// Measured statistics of ridged octaves (see tests::calib).
const RIDGE_M0: f32 = 0.5926;
const RIDGE_M1: f32 = 0.5164;
const RIDGE_VR: f32 = 1.0944;
const RIDGE_COV: f32 = 0.449;
const RIDGE_NORM: f32 = 0.71;
/// Constant per-octave offset: keeps all octaves from vanishing at the same nodes.
const OCT_OFF_X: f32 = 0.754_877_7;
const OCT_OFF_Y: f32 = 0.569_840_3;

/// 16 unit gradients, offset by 11.25° to avoid aligning with the axes.
const GRAD: [[f32; 2]; 16] = [
    [0.9807853, 0.1950903],
    [0.8314696, 0.5555702],
    [0.5555702, 0.8314696],
    [0.1950903, 0.9807853],
    [-0.1950903, 0.9807853],
    [-0.5555702, 0.8314696],
    [-0.8314696, 0.5555702],
    [-0.9807853, 0.1950903],
    [-0.9807853, -0.1950903],
    [-0.8314696, -0.5555702],
    [-0.5555702, -0.8314696],
    [-0.1950903, -0.9807853],
    [0.1950903, -0.9807853],
    [0.5555702, -0.8314696],
    [0.8314696, -0.5555702],
    [0.9807853, -0.1950903],
];

/// Wraps a lattice index (per <= 0: no wrapping).
#[inline(always)]
fn fold(i: i32, per: i32) -> i32 {
    if per > 0 {
        i.rem_euclid(per)
    } else {
        i
    }
}

/// Row part of h2, factored out to compute it once per row.
#[inline(always)]
fn row_hash(iy: i32, seed: u32) -> u32 {
    hash_u32((iy as u32) ^ seed.wrapping_mul(0x85EB_CA6B).wrapping_add(0xC2B2_AE35))
}

/// h2(ix, iy, seed) == col_hash(ix, row_hash(iy, seed)).
#[inline(always)]
fn col_hash(ix: i32, rh: u32) -> u32 {
    hash_u32((ix as u32).wrapping_mul(0x9E37_79B1) ^ rh)
}

#[inline(always)]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

use crate::util::{dot, smoothstep};

#[inline(always)]
fn grad_dot(h: u32, dx: f32, dy: f32) -> f32 {
    let g = GRAD[(h >> 28) as usize];
    g[0] * dx + g[1] * dy
}

/// 3D lattice hash.
#[inline(always)]
fn h3(ix: i32, iy: i32, iz: i32, seed: u32) -> u32 {
    col_hash(
        ix,
        row_hash(iy, seed ^ hash_u32((iz as u32).wrapping_mul(0x27D4_EB2F))),
    )
}

/// 3D value noise (quintic), output in [0, 1].
pub fn value3(p: [f32; 3], seed: u32) -> f32 {
    let i = p.map(|v| v.floor());
    let f = [p[0] - i[0], p[1] - i[1], p[2] - i[2]];
    let ii = i.map(|v| v as i32);
    let u = f.map(fade);
    let at = |dx: i32, dy: i32, dz: i32| u01(h3(ii[0] + dx, ii[1] + dy, ii[2] + dz, seed));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let plane = |dz| {
        lerp(
            lerp(at(0, 0, dz), at(1, 0, dz), u[0]),
            lerp(at(0, 1, dz), at(1, 1, dz), u[0]),
            u[1],
        )
    };
    lerp(plane(0), plane(1), u[2]).clamp(0.0, 1.0)
}

/// 3D Perlin noise, output in [0, 1] centred on 0.5, spread like [`perlin`].
pub fn perlin3(p: [f32; 3], seed: u32) -> f32 {
    (0.5 + perlin3_s(p, seed) * PERLIN_SCALE).clamp(0.0, 1.0)
}

/// Signed 3D Perlin (12 edge gradients), scaled to the spread of the 2D one.
fn perlin3_s(p: [f32; 3], seed: u32) -> f32 {
    const G: [[f32; 3]; 12] = [
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
        [1.0, -1.0, 0.0],
        [-1.0, -1.0, 0.0],
        [1.0, 0.0, 1.0],
        [-1.0, 0.0, 1.0],
        [1.0, 0.0, -1.0],
        [-1.0, 0.0, -1.0],
        [0.0, 1.0, 1.0],
        [0.0, -1.0, 1.0],
        [0.0, 1.0, -1.0],
        [0.0, -1.0, -1.0],
    ];
    let i = p.map(|v| v.floor());
    let f = [p[0] - i[0], p[1] - i[1], p[2] - i[2]];
    let ii = i.map(|v| v as i32);
    let u = f.map(fade);
    let at = |dx: i32, dy: i32, dz: i32| {
        let g = G[(h3(ii[0] + dx, ii[1] + dy, ii[2] + dz, seed) >> 8) as usize % 12];
        g[0] * (f[0] - dx as f32) + g[1] * (f[1] - dy as f32) + g[2] * (f[2] - dz as f32)
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let plane = |dz| {
        lerp(
            lerp(at(0, 0, dz), at(1, 0, dz), u[0]),
            lerp(at(0, 1, dz), at(1, 1, dz), u[0]),
            u[1],
        )
    };
    lerp(plane(0), plane(1), u[2]) * PERLIN3_K
}

/// Signed Perlin, in [-sqrt(2)/2, sqrt(2)/2].
#[inline]
fn perlin_s(x: f32, y: f32, per: [i32; 2], seed: u32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let ix = x0 as i32;
    let iy = y0 as i32;
    let ix0 = fold(ix, per[0]);
    let ix1 = fold(ix.wrapping_add(1), per[0]);
    let r0 = row_hash(fold(iy, per[1]), seed);
    let r1 = row_hash(fold(iy.wrapping_add(1), per[1]), seed);
    let a = grad_dot(col_hash(ix0, r0), fx, fy);
    let b = grad_dot(col_hash(ix1, r0), fx - 1.0, fy);
    let c = grad_dot(col_hash(ix0, r1), fx, fy - 1.0);
    let d = grad_dot(col_hash(ix1, r1), fx - 1.0, fy - 1.0);
    let u = fade(fx);
    let v = fade(fy);
    let top = a + (b - a) * u;
    let bot = c + (d - c) * u;
    top + (bot - top) * v
}

/// Period and scale factors of an octave at frequency `freq`.
#[inline(always)]
fn octave(per: [i32; 2], freq: f32) -> ([i32; 2], f32, f32) {
    #[inline(always)]
    fn axis(p: i32, freq: f32) -> (i32, f32) {
        if p > 0 {
            let q = ((p as f32 * freq).round() as i32).max(1);
            (q, q as f32 / p as f32)
        } else {
            (0, freq)
        }
    }
    let (px, sx) = axis(per[0], freq);
    let (py, sy) = axis(per[1], freq);
    ([px, py], sx, sy)
}

/// Radii of 3 box blurs approximating a Gaussian with std dev sigma.
fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let s2 = 12.0 * sigma * sigma;
    let wi = (s2 / n + 1.0).sqrt();
    let mut wl = wi.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wlf = wl as f32;
    let m = ((s2 - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0)).round() as i64;
    let mut out = [0usize; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let size = if (i as i64) < m { wl } else { wl + 2 };
        *o = ((size - 1) / 2) as usize;
    }
    out
}

/// One box blur of radius r over a row of n pixels with ch channels (sliding window).
fn box_pass(row: &mut [f32], pad: &mut Vec<f32>, n: usize, ch: usize, r: usize, tile: bool) {
    let m = n + 2 * r;
    pad.clear();
    pad.resize(m * ch, 0.0);
    let ni = n as isize;
    for k in 0..m {
        let s = k as isize - r as isize;
        let s = if (0..ni).contains(&s) {
            s
        } else if tile {
            s.rem_euclid(ni)
        } else {
            s.clamp(0, ni - 1)
        } as usize;
        pad[k * ch..(k + 1) * ch].copy_from_slice(&row[s * ch..(s + 1) * ch]);
    }
    let win = 2 * r + 1;
    let inv = 1.0 / win as f64;
    for c in 0..ch {
        let mut sum = 0.0f64;
        for k in 0..win {
            sum += pad[k * ch + c] as f64;
        }
        row[c] = (sum * inv) as f32;
        for i in 1..n {
            sum += pad[(i + win - 1) * ch + c] as f64 - pad[(i - 1) * ch + c] as f64;
            row[i * ch + c] = (sum * inv) as f32;
        }
    }
}

/// dst(x, y) = src(y, x), pixel by pixel (ch floats).
fn transpose(src: &[f32], dst: &mut [f32], res: usize, ch: usize) {
    crate::par::rows(dst, res * ch, |y, row| {
        for x in 0..res {
            let s = (x * res + y) * ch;
            row[x * ch..(x + 1) * ch].copy_from_slice(&src[s..s + ch]);
        }
    });
}

/// Cast shadow of a height field (`res`², 1 channel): each pixel looks back toward the light,
/// against `dir` (unit vector in uv, where shadows fall), up to `len` uv; a step of 1 in height
/// casts a shadow `len` long. Returns clamp(depth below the occluders' horizon / `soft`) in 0..1.
/// Wrapped axes sample across the border, the others clamp.
pub fn shadow(data: &[f32], res: usize, s: [f32; 4], tile: [bool; 2]) -> Vec<f32> {
    let n = res as f32;
    let [ux, uy, len, soft] = s;
    // length in pixels, at most 512 samples (a stride beyond that)
    let px = (len * n).max(1.0);
    let steps = px.ceil().min(512.0) as usize;
    let step = px / steps as f32;
    let fetch = |x: i64, y: i64| {
        let r = res as i64;
        let c = |v: i64, t: bool| {
            if t {
                v.rem_euclid(r)
            } else {
                v.clamp(0, r - 1)
            }
        };
        data[(c(y, tile[1]) * r + c(x, tile[0])) as usize]
    };
    let sample = |x: f32, y: f32| {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let a = fetch(x0, y0) * (1.0 - fx) + fetch(x0 + 1, y0) * fx;
        let b = fetch(x0, y0 + 1) * (1.0 - fx) + fetch(x0 + 1, y0 + 1) * fx;
        a * (1.0 - fy) + b * fy
    };
    crate::par::map(res * res, |i| {
        let (x, y) = ((i % res) as f32, (i / res) as f32);
        let h = data[i];
        let mut depth = 0.0f32;
        for k in 1..=steps {
            let t = k as f32 * step;
            let o = sample(x - ux * t, y - uy * t);
            depth = depth.max(o - h - t / px);
        }
        (depth / soft).clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scatter_is_sparse_periodic_and_round() {
        let (mut inside, mut n) = (0, 0);
        for k in 0..20000 {
            let (x, y) = (k as f32 * 0.0137 % 6.0, k as f32 * 0.0071 % 4.0);
            let a = scatter(x, y, [6, 4], 7, 0.3, 0.3);
            let b = scatter(x + 6.0, y - 4.0, [6, 4], 7, 0.3, 0.3);
            assert!((a.d - b.d).abs() < 1e-3 && a.id == b.id);
            inside += (a.d < 1.0) as i32;
            n += 1;
        }
        // about chance * pi * size^2 (radii 0.6..1.4 x size) of the area
        let f = inside as f32 / n as f32;
        assert!(f > 0.03 && f < 0.15, "spot area {f}");
        assert_eq!(scatter(0.5, 0.5, [0, 0], 7, 0.0, 0.3).d, 9.0);
        // a spot reaches 0 at its centre
        let s = scatter(1.3, 2.2, [0, 0], 1, 1.0, 0.3);
        assert!(scatter(s.cx, s.cy, [0, 0], 1, 1.0, 0.3).d < 1e-4);
    }

    const PER: [i32; 2] = [4, 3];
    const PTS: [(f32, f32); 8] = [
        (0.13, 0.27),
        (1.71, 2.33),
        (3.92, 0.05),
        (2.5, 1.5),
        (-0.37, -1.21),
        (0.01, 2.99),
        (3.33, 1.77),
        (-5.61, 7.42),
    ];

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn stats(mut f: impl FnMut(f32, f32) -> f32) -> (f32, f32, f32, f32) {
        let (mut s, mut s2, mut lo, mut hi) = (0.0f64, 0.0f64, f32::MAX, f32::MIN);
        let n = 400;
        for j in 0..n {
            for i in 0..n {
                let v = f(i as f32 * 0.1731 + 0.011, j as f32 * 0.1913 + 0.007);
                s += v as f64;
                s2 += (v as f64) * (v as f64);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        let c = (n * n) as f64;
        let m = s / c;
        (m as f32, ((s2 / c - m * m).max(0.0)).sqrt() as f32, lo, hi)
    }

    #[test]
    fn irregular_steps_stay_ordered_and_vary() {
        // monotonic over 400 steps, widths spread around 1, identity without irr
        let w: Vec<f32> = (0..400)
            .map(|k| irregular(k as f32 + 1.0, 0.5, 7) - irregular(k as f32, 0.5, 7))
            .collect();
        assert!(w.iter().all(|&d| d > 0.0), "{w:?}");
        let (lo, hi) = w
            .iter()
            .fold((9.0f32, 0.0f32), |a, &d| (a.0.min(d), a.1.max(d)));
        assert!(lo < 0.8 && hi > 1.2, "{lo} {hi}");
        assert_eq!(irregular(3.7, 0.0, 7), 3.7);
    }

    #[test]
    fn sparse_cells_are_periodic_and_sparse() {
        let got = |x: f32| {
            sparse_cells(x, 5, 3, 0.3)
                .map(|(i, h)| (i.rem_euclid(5), h))
                .collect::<Vec<_>>()
        };
        for k in 0..50 {
            let x = k as f32 * 0.1;
            assert_eq!(got(x), got(x + 5.0));
        }
        let n: usize = (0..1000)
            .map(|i| {
                sparse_cells(i as f32 + 0.5, 0, 9, 0.3)
                    .filter(|c| c.0 == i)
                    .count()
            })
            .sum();
        assert!((200..400).contains(&n), "{n}");
    }

    #[test]
    fn hash_basics() {
        assert_eq!(h2(3, -7, 9), col_hash(3, row_hash(-7, 9)));
        assert_ne!(h2(1, 2, 0), h2(2, 1, 0));
        assert_ne!(h2(1, 2, 0), h2(1, 2, 1));
        assert!(u01(u32::MAX) < 1.0);
        assert_eq!(u01(0), 0.0);
    }

    #[test]
    fn periodic_noises() {
        for seed in [0u32, 7, 12345] {
            for &(x, y) in &PTS {
                for (dx, dy) in [(4.0f32, 0.0f32), (0.0, 3.0), (-4.0, 3.0), (8.0, -6.0)] {
                    let (x2, y2) = (x + dx, y + dy);
                    assert!(
                        close(value(x, y, PER, seed), value(x2, y2, PER, seed)),
                        "value"
                    );
                    assert!(
                        close(perlin(x, y, PER, seed), perlin(x2, y2, PER, seed)),
                        "perlin"
                    );
                    for (g, l) in [(0.5f32, 2.0f32), (0.6, 2.17), (0.5, 3.0)] {
                        assert!(
                            close(
                                fbm(x, y, PER, seed, 6, g, l),
                                fbm(x2, y2, PER, seed, 6, g, l)
                            ),
                            "fbm {x} {y} {g} {l}"
                        );
                        assert!(
                            close(
                                ridged(x, y, PER, seed, 6, g, l),
                                ridged(x2, y2, PER, seed, 6, g, l)
                            ),
                            "ridged {x} {y} {g} {l}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn periodic_one_axis_only() {
        let per = [4, 0];
        assert!(close(perlin(0.3, 0.7, per, 1), perlin(4.3, 0.7, per, 1)));
        assert!(!close(perlin(0.3, 0.7, per, 1), perlin(0.3, 3.7, per, 1)));
        assert!(!close(
            perlin(0.3, 0.7, [0, 0], 1),
            perlin(4.3, 0.7, [0, 0], 1)
        ));
    }

    #[test]
    fn periodic_voronoi() {
        for seed in [0u32, 3, 99] {
            for jit in [0.0f32, 0.5, 1.0] {
                for &(x, y) in &PTS {
                    for (dx, dy) in [(4.0f32, 0.0f32), (0.0, 3.0), (-4.0, -3.0)] {
                        let a = voronoi(x, y, PER, seed, jit);
                        let b = voronoi(x + dx, y + dy, PER, seed, jit);
                        assert!(close(a.f1, b.f1), "f1");
                        assert!(close(a.f2, b.f2), "f2");
                        assert!(close(a.edge, b.edge), "edge");
                        if a.edge > 1e-3 {
                            assert_eq!(a.id, b.id, "id");
                            assert!(close(a.cx + dx, b.cx) && close(a.cy + dy, b.cy), "center");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn voronoi_sanity() {
        let mut ids = std::collections::HashSet::new();
        for j in 0..200 {
            for i in 0..200 {
                let (x, y) = (i as f32 * 0.0537 - 3.0, j as f32 * 0.0611 - 2.0);
                let v = voronoi(x, y, [0, 0], 5, 1.0);
                assert!(v.f1 >= 0.0 && v.f1 <= v.f2 + 1e-6);
                assert!(v.edge >= 0.0 && v.edge <= v.f1.max(v.f2) + 1e-4);
                assert!((0.0..1.0).contains(&v.id));
                // the center is at distance f1
                let d = ((v.cx - x).powi(2) + (v.cy - y).powi(2)).sqrt();
                assert!((d - v.f1).abs() < 1e-3);
                // the border distance is bounded by the half-difference f2 - f1 ... and the inverse
                assert!(
                    v.edge <= 0.5 * (v.f2 * v.f2 - v.f1 * v.f1) / (v.f2 - v.f1).max(1e-6) + 1e-3
                );
                ids.insert(v.id.to_bits());
            }
        }
        assert!(ids.len() > 50);
        // regular grid: jitter 0, cell center
        let v = voronoi(2.5, 7.5, [0, 0], 1, 0.0);
        assert!(v.f1 < 1e-6 && close(v.f2, 1.0) && close(v.edge, 0.5));
        // period 1: must not degenerate
        let v = voronoi(0.3, 0.6, [1, 1], 1, 1.0);
        assert!(v.edge.is_finite() && v.edge <= 0.5 + 1e-4 && v.f2 >= v.f1);
    }

    fn brk(per: [i32; 2], jitter: f32, bevel: f32) -> BrkP {
        BrkP {
            w: 0.5,
            h: 0.25,
            mortar: 0.03,
            offset: 0.5,
            jitter,
            bevel,
            per,
            seed: 11,
        }
    }

    #[test]
    fn periodic_bricks() {
        for jitter in [0.0f32, 0.6, 1.0] {
            for offset in [0.5f32, 0.3, 0.0] {
                let mut p = brk(PER, jitter, 0.02);
                p.offset = offset;
                let (px, py) = (PER[0] as f32 * p.w, PER[1] as f32 * p.h);
                for j in 0..40 {
                    for i in 0..40 {
                        let (x, y) = (i as f32 * 0.0537 - 0.4, j as f32 * 0.0211 - 0.3);
                        let a = bricks(x, y, &p);
                        for (dx, dy) in [(px, 0.0f32), (0.0, py), (-px, 2.0 * py)] {
                            let b = bricks(x + dx, y + dy, &p);
                            if a.edge < 1e-3 {
                                continue; // on a joint: the brick identity may flip
                            }
                            assert_eq!(a.id, b.id, "id {x} {y} {jitter} {offset}");
                            assert!(close(a.mask, b.mask), "mask");
                            assert!(close(a.edge, b.edge), "edge");
                            assert!(close(a.lx, b.lx) && close(a.ly, b.ly), "local");
                            assert!(a.col == b.col && a.row == b.row);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bricks_shape() {
        // no jitter: brick [0, w) x [0, h) on row 0
        let p = brk([0, 0], 0.0, 0.0);
        let b = bricks(0.25, 0.125, &p);
        assert!(close(b.lx, 0.5) && close(b.ly, 0.5) && close(b.edge, 0.125) && b.mask == 1.0);
        assert_eq!((b.col, b.row), (0.0, 0.0));
        assert_eq!(bricks(0.005, 0.125, &p).mask, 0.0);
        assert_eq!(bricks(0.25, 0.245, &p).mask, 0.0);
        // row 1 offset by half a brick: vertical joint at x = 0.25
        assert_eq!(bricks(0.2501, 0.375, &p).mask, 0.0);
        assert_eq!(bricks(0.0, 0.375, &p).mask, 1.0);
        // with jitter: brick width >= 0.2 w, bounded values, varied ids
        let p = brk([0, 0], 1.0, 0.05);
        let mut ids = std::collections::HashSet::new();
        for j in 0..150 {
            for i in 0..150 {
                let b = bricks(i as f32 * 0.0331 - 2.0, j as f32 * 0.0177 - 1.0, &p);
                assert!((0.0..=1.0).contains(&b.mask) && (0.0..1.0).contains(&b.id));
                assert!((0.0..=1.0).contains(&b.lx) && (0.0..=1.0).contains(&b.ly));
                assert!(b.edge >= 0.0 && b.edge <= 0.125 + 1e-5);
                ids.insert(b.id.to_bits());
            }
        }
        assert!(ids.len() > 30);
        // compare against an exhaustive joint search (row 0, no offset)
        let p = BrkP {
            w: 1.0,
            h: 100.0,
            mortar: 0.0,
            offset: 0.0,
            jitter: 1.0,
            bevel: 0.0,
            per: [0, 0],
            seed: 5,
        };
        let jpos = |k: i32| k as f32 + 0.8 * (u01(h2(k, 0, 5)) - 0.5);
        let mut zero = 0;
        for i in 0..4000 {
            let x = i as f32 * 0.00731 - 9.0;
            let b = bricks(x, 50.0, &p);
            let k0 = x.floor() as i32;
            let mut best = f32::MAX;
            for k in k0 - 2..=k0 + 3 {
                best = best.min((x - jpos(k)).abs());
            }
            assert!(
                (b.edge - best).abs() < 1e-4,
                "edge {x}: {} vs {best}",
                b.edge
            );
            assert!(
                jpos(b.col as i32) <= x + 1e-4 && x <= jpos(b.col as i32 + 1) + 1e-4,
                "col {x}"
            );
            if b.edge == 0.0 {
                zero += 1;
            }
        }
        assert!(zero < 5);
    }

    #[test]
    fn ranges() {
        for seed in 0..3u32 {
            let (m, sd, lo, hi) = stats(|x, y| value(x, y, [0, 0], seed));
            assert!(
                lo >= 0.0 && hi <= 1.0 && (m - 0.5).abs() < 0.03 && sd > 0.1,
                "value {m} {sd}"
            );
            let (m, sd, lo, hi) = stats(|x, y| perlin(x, y, [0, 0], seed));
            assert!(
                lo >= 0.0 && hi <= 1.0 && (m - 0.5).abs() < 0.02,
                "perlin {m}"
            );
            assert!((0.13..0.22).contains(&sd), "perlin sd {sd}");
            assert!(lo < 0.15 && hi > 0.85, "perlin range {lo} {hi}");
            for oct in [0u32, 1, 3, 8] {
                let (_, _, lo, hi) = stats(|x, y| fbm(x, y, [0, 0], seed, oct, 0.5, 2.0));
                assert!(lo >= 0.0 && hi <= 1.0);
                let (_, _, lo, hi) = stats(|x, y| ridged(x, y, [0, 0], seed, oct, 0.5, 2.0));
                assert!(lo >= 0.0 && hi <= 1.0);
            }
        }
        // lattice nodes: perlin is exactly 0.5
        assert_eq!(perlin(3.0, -2.0, [0, 0], 4), 0.5);
        for s in [0.0f32, 0.1, 0.35, 0.5, 0.99] {
            for w in [0.0f32, 0.3, 1.0] {
                for soft in [0.0f32, 0.1] {
                    let v = stripes(s, w, soft);
                    assert!((0.0..=1.0).contains(&v));
                    assert!(close(v, stripes(s + 3.0, w, soft)));
                }
            }
        }
        assert_eq!(stripes(0.1, 0.3, 0.0), 1.0);
        assert_eq!(stripes(0.5, 0.3, 0.0), 0.0);
    }

    #[test]
    fn fbm_std() {
        for (gain, lac) in [(0.5f32, 2.0f32), (0.65, 2.0), (0.4, 2.5)] {
            for oct in [1u32, 2, 4, 6, 8] {
                let (m, sd, _, _) = stats(|x, y| fbm(x, y, [0, 0], 42, oct, gain, lac));
                assert!((m - 0.5).abs() < 0.03, "fbm mean {m}");
                assert!((0.13..0.22).contains(&sd), "fbm std {sd} (oct {oct})");
                let (m, sd, _, _) = stats(|x, y| ridged(x, y, [0, 0], 42, oct, gain, lac));
                assert!((m - 0.5).abs() < 0.06, "ridged mean {m}");
                assert!((0.12..0.23).contains(&sd), "ridged std {sd} (oct {oct})");
            }
        }
        // periodic: same statistics
        let (_, sd, _, _) = stats(|x, y| fbm(x, y, [16, 16], 3, 5, 0.5, 2.0));
        assert!((0.13..0.22).contains(&sd), "fbm periodic std {sd}");
    }

    #[test]
    fn gauss_moments() {
        let (mut s, mut s2) = (0.0f64, 0.0f64);
        let n = 300u32;
        for y in 0..n {
            for x in 0..n {
                let g = gauss(x, y, 77) as f64;
                assert!(g.is_finite());
                s += g;
                s2 += g * g;
            }
        }
        let c = (n * n) as f64;
        let m = s / c;
        let sd = (s2 / c - m * m).sqrt();
        assert!(m.abs() < 0.02 && (sd - 1.0).abs() < 0.02, "gauss {m} {sd}");
        assert_ne!(gauss(1, 2, 3), gauss(2, 1, 3));
        assert_ne!(gauss(1, 2, 3), gauss(1, 2, 4));
    }

    fn mean(d: &[f32]) -> f64 {
        d.iter().map(|&v| v as f64).sum::<f64>() / d.len() as f64
    }

    #[test]
    fn blur_mean_and_wrap() {
        let (res, ch) = (64usize, 3usize);
        let mut img = vec![0.0f32; res * res * ch];
        for (i, v) in img.iter_mut().enumerate() {
            *v = u01(hash_u32(i as u32));
        }
        let m0: Vec<f64> = (0..ch)
            .map(|c| mean(&img.iter().skip(c).step_by(ch).copied().collect::<Vec<_>>()))
            .collect();
        let mut b = img.clone();
        blur(&mut b, res, ch, 2.5, [true; 2]);
        for (c, &m0c) in m0.iter().enumerate() {
            let m = mean(&b.iter().skip(c).step_by(ch).copied().collect::<Vec<_>>());
            assert!((m - m0c).abs() < 1e-4, "channel {c} mean: {m} vs {}", m0c);
        }
        let var = |d: &[f32]| {
            let m = mean(d);
            d.iter().map(|&v| (v as f64 - m).powi(2)).sum::<f64>() / d.len() as f64
        };
        assert!(var(&b) < 0.1 * var(&img));

        // corner impulse: with wrap it spills symmetrically to the other side
        let res = 32usize;
        let at = |d: &[f32], x: usize, y: usize| d[y * res + x];
        let mut imp = vec![0.0f32; res * res];
        imp[0] = 1.0;
        let mut t = imp.clone();
        blur(&mut t, res, 1, 2.0, [true; 2]);
        assert!((t.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        assert!(
            at(&t, res - 1, 0) > 1e-3
                && at(&t, 0, res - 1) > 1e-3
                && at(&t, res - 1, res - 1) > 1e-4
        );
        assert!(close(at(&t, res - 1, 0), at(&t, 1, 0)) && close(at(&t, 0, res - 1), at(&t, 0, 1)));
        assert!(close(at(&t, 2, 0), at(&t, 0, 2)), "row/column isotropy");
        // Gaussian shape: measured std dev ~ sigma
        let mut v2 = 0.0f64;
        for y in 0..res {
            for x in 0..res {
                let dx = if x > res / 2 {
                    x as f64 - res as f64
                } else {
                    x as f64
                };
                v2 += dx * dx * at(&t, x, y) as f64;
            }
        }
        assert!(
            (v2.sqrt() - 2.0).abs() < 0.25,
            "measured sigma {}",
            v2.sqrt()
        );

        // clamp: nothing crosses over, a constant image stays constant
        let mut c = imp.clone();
        blur(&mut c, res, 1, 2.0, [false; 2]);
        assert_eq!(at(&c, res - 1, 0), 0.0);
        assert_eq!(at(&c, 0, res - 1), 0.0);
        assert!(at(&c, 0, 0) > at(&t, 0, 0));
        let mut k = vec![0.37f32; res * res * 2];
        blur(&mut k, res, 2, 5.0, [false; 2]);
        assert!(k.iter().all(|&v| (v - 0.37).abs() < 1e-5));

        // radius larger than the image, zero sigma, huge or infinite sigma: no panic
        for s in [1e30f32, f32::INFINITY] {
            let mut h = img.clone();
            blur(&mut h, 64, 3, s, [true; 2]);
            assert!((mean(&h) - mean(&img)).abs() < 1e-3);
        }
        let mut big = img.clone();
        blur(&mut big, 64, 3, 200.0, [true; 2]);
        assert!((mean(&big) - mean(&img)).abs() < 1e-4);
        let mut z = img.clone();
        blur(&mut z, 64, 3, 0.0, [true; 2]);
        assert_eq!(z, img);
    }

    #[test]
    fn perlin3_spread() {
        // the 3D Perlin spreads like the 2D one (fbm/ridged constants are shared)
        let sd = |f: &dyn Fn(f32, f32, f32) -> f32| {
            let (mut s, mut s2, n) = (0.0f64, 0.0f64, 40_000);
            let mut h = 9u32;
            for _ in 0..n {
                let mut r = || {
                    h = hash_u32(h);
                    u01(h) * 50.0
                };
                let v = f(r(), r(), r()) as f64;
                s += v;
                s2 += v * v;
            }
            (s2 / n as f64 - (s / n as f64).powi(2)).sqrt()
        };
        let d2 = sd(&|x, y, _| perlin_s(x, y, [0, 0], 3));
        let d3 = sd(&|x, y, z| perlin3_s([x, y, z], 3));
        eprintln!("perlin sd 2D {d2:.4} 3D {d3:.4} ratio {:.4}", d2 / d3);
        assert!((d3 / d2 - 1.0).abs() < 0.03, "{d2} {d3}");
    }

    /// 3D rosettes: deterministic, spread over every plane, continuous across a fold.
    #[test]
    fn rosettes3_cover_every_plane() {
        let k = RosP {
            n: 5.0,
            size: 0.4,
            width: 1.0,
            open: 0.35,
            jitter: 0.6,
            dots: 0.0,
            wobble: 0.5,
            gap: 0.08,
            vary: 0.4,
            warp: 0.3,
            solo: 0.1,
            flecks: 0.35,
        };
        for nrm in [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.6, 0.8]] {
            let (mut dark, mut n) = (0.0, 0);
            for i in 0..4000 {
                let (a, b) = ((i % 63) as f32 * 0.11, (i / 63) as f32 * 0.11);
                // a point of the plane through 1.3 with normal nrm
                let t = if nrm[2] > 0.5 {
                    [a, b, 1.3]
                } else if nrm[0] > 0.5 {
                    [1.3, a, b]
                } else {
                    [a, 1.3 + 0.8 * b, -0.6 * b]
                };
                let r = rosettes3(t, nrm, 3, k);
                assert_eq!(r.ring, rosettes3(t, nrm, 3, k).ring);
                assert!((0.0..=1.0).contains(&r.ring) && (0.0..=1.0).contains(&r.spot));
                dark += r.ring.max(r.spot);
                n += 1;
            }
            let m = dark / n as f32;
            assert!(m > 0.03 && m < 0.5, "{nrm:?}: {m}");
        }
        // two faces meeting at an edge see the same pattern there
        let (p, mut diff) = ([0.5, 0.5, 0.5], 0.0f32);
        for i in 0..200 {
            let q = [p[0] + i as f32 * 0.037, p[1], p[2]];
            let a = rosettes3(q, [0.0, 0.0, 1.0], 3, k);
            let b = rosettes3(q, [0.0, 1.0, 0.0], 3, k);
            diff += (a.ring.max(a.spot) - b.ring.max(b.spot)).abs();
        }
        assert!(diff / 200.0 < 0.35, "{}", diff / 200.0);
    }
}

#[cfg(test)]
mod voronoi3_tests {
    use super::*;

    /// Without jitter the cells are the unit cubes: f1 from the centre, edge to the nearest face.
    #[test]
    fn regular_3d_cells_are_unit_cubes() {
        let v = voronoi3([2.6, -0.3, 5.9], 7, 0.0);
        let c = [2.5f32, -0.5, 5.5];
        let f1 =
            ((2.6f32 - c[0]).powi(2) + (-0.3f32 - c[1]).powi(2) + (5.9f32 - c[2]).powi(2)).sqrt();
        assert!((v.f1 - f1).abs() < 1e-4, "{} vs {f1}", v.f1);
        assert!((v.edge - 0.1).abs() < 1e-4, "edge {}", v.edge);
        assert!(v.f2 >= v.f1);
        // a point and its neighbour across a face are in different cells, same cell inside
        let a = voronoi3([0.4, 0.4, 0.4], 7, 1.0).id;
        assert_eq!(a, voronoi3([0.41, 0.4, 0.4], 7, 1.0).id);
        let ids: std::collections::BTreeSet<u32> = (0..50)
            .map(|k| (voronoi3([k as f32 * 0.37, 0.2, -1.3], 7, 1.0).id * 1e6) as u32)
            .collect();
        assert!(
            ids.len() > 8,
            "few distinct cells along a line: {}",
            ids.len()
        );
    }
}

#[cfg(test)]
mod ros_density_tests {
    use super::*;
    /// Share of unit tiles of a plane where no rosette is cut (nearest d > 1).
    fn empty_tiles(z: f32, nrm: [f32; 3], size: f32, jitter: f32) -> f32 {
        let k = RosP {
            n: 5.0,
            size,
            width: 1.0,
            open: 0.35,
            jitter,
            dots: 0.0,
            wobble: 0.5,
            gap: 0.08,
            vary: 0.0,
            warp: 0.0,
            solo: 0.1,
            flecks: 0.0,
        };
        let mut empty = 0;
        for tx in 0..20 {
            for ty in 0..20 {
                let mut hit = false;
                for s in 0..64 {
                    let (a, b) = (
                        tx as f32 + (s % 8) as f32 / 8.0,
                        ty as f32 + (s / 8) as f32 / 8.0,
                    );
                    let p = if nrm[2] > 0.9 {
                        [a, b, z]
                    } else {
                        [a, z + 0.7 * b, 0.7 * b]
                    };
                    if rosettes3(p, nrm, 7, k).d < 1.0 {
                        hit = true;
                        break;
                    }
                }
                if !hit {
                    empty += 1;
                }
            }
        }
        empty as f32 / 400.0
    }
    /// 3D rosettes cover a face the same wherever it lies in the lattice and however it is
    /// turned: a face along the rows of centres used to stay bare (87 % empty at size 0.25).
    #[test]
    fn rosettes3_cover_any_face_evenly() {
        let tilted = [
            0.0,
            -std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
        ];
        for size in [0.25f32, 0.4] {
            let mut e = vec![];
            for z in [0.0f32, 0.25, 0.5] {
                e.push(empty_tiles(z, [0.0, 0.0, 1.0], size, 0.6));
                e.push(empty_tiles(z, tilted, size, 0.6));
            }
            let (lo, hi) = e
                .iter()
                .fold((1.0f32, 0.0f32), |m, &x| (m.0.min(x), m.1.max(x)));
            assert!(hi < 0.25 && hi - lo < 0.15, "size {size}: {e:?}");
        }
    }

    #[test]
    fn creases_are_periodic_plateaus_with_finer_fainter_levels() {
        let k = CreaseP {
            levels: 3,
            width: 0.08,
            fade: 0.5,
            wiggle: 0.3,
            breaks: 0.0,
            round: 0.0,
        };
        let per = [5, 3];
        let (mut flat, mut n) = (0, 0);
        for i in 0..4000 {
            let (x, y) = (u01(hash_u32(i)) * 5.0, u01(hash_u32(i ^ 0xABCD)) * 3.0);
            let a = creases(x, y, per, 7, k);
            let b = creases(x + 5.0, y - 3.0, per, 7, k);
            assert!((a.h - b.h).abs() < 1e-4 && (a.line - b.line).abs() < 1e-4);
            assert!((0.0..=1.0).contains(&a.h) && (a.h + a.line - 1.0).abs() < 1e-5);
            flat += (a.h > 0.999) as i32;
            n += 1;
        }
        // thin creases: most of the surface is plateau
        assert!(flat * 10 > n * 3, "{flat}/{n}");
        // a lone finer level is at most `fade` deep
        let one = |levels| creases(0.37, 0.81, per, 7, CreaseP { levels, ..k });
        assert!(one(3).line >= one(1).line);
        // `round` shoulders the cells: h drops, line (colour) does not move
        let r = creases(0.37, 0.81, per, 7, CreaseP { round: 0.3, ..k });
        assert!(r.h <= one(3).h && r.line == one(3).line);
    }

    #[test]
    fn strata_are_periodic_stepped_layers() {
        let k = StrataP {
            irr: 0.6,
            warp: 0.5,
            chips: 3.0,
            shift: 0.35,
            dip: 0.6,
            width: 0.1,
            levels: 3,
            fade: 0.55,
        };
        let per = [4, 7];
        let (mut steps, mut ids) = (0, std::collections::BTreeSet::new());
        for i in 0..4000 {
            let (x, y) = (u01(hash_u32(i)) * 4.0, u01(hash_u32(i ^ 0xABCD)) * 7.0);
            let a = strata(x, y, per, 7, k);
            let b = strata(x + 4.0, y - 7.0, per, 7, k);
            assert!((a.h - b.h).abs() < 1e-3 && (a.line - b.line).abs() < 1e-3, "{x} {y}");
            assert!((0.0..=1.0).contains(&a.h) && (0.0..=1.0).contains(&a.line));
            assert!((0.0..1.0).contains(&a.t));
            ids.insert((a.id * 1e6) as u32);
            // a ledge: h jumps across a small step up the layers
            let c = strata(x, y + 0.02, per, 7, StrataP { levels: 1, ..k });
            let d = strata(x, y, per, 7, StrataP { levels: 1, ..k });
            steps += ((c.h - d.h).abs() > 0.1) as i32;
        }
        // with chips, each flake of a layer has its own id
        let row: std::collections::BTreeSet<u32> = (0..40)
            .map(|i| (strata(i as f32 * 0.1, 3.5, per, 7, k).id * 1e6) as u32)
            .collect();
        assert!(row.len() >= 4, "{}", row.len());
        assert!(ids.len() >= 5, "{}", ids.len());
        assert!(steps > 20, "{steps}");
    }
}
