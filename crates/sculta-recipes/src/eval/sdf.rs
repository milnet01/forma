//! Signed distances of the shapes, coverage masks and text ink.
use super::{bc, ev, font, sel_idx, Ctx, TextN, TextSrc};

/// Automatic edge of `fill`/`stroke`: half-width of the ramp, in pixels.
pub(super) const AUTO_SOFT: f32 = 1.0;

/// Smoothstep from 0 to 1 over t = 0..1 (a step at 0 when t is not finite).
#[inline]
pub(super) fn smooth01(t: f32) -> f32 {
    if t.is_nan() {
        return 0.0;
    }
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Coverage of the inside (d < 0): smoothstep over d = -soft..soft.
#[inline]
pub(super) fn cover(d: f32, soft: f32) -> f32 {
    if soft > 0.0 {
        1.0 - smooth01((d + soft) / (2.0 * soft))
    } else if d < 0.0 {
        1.0
    } else if d == 0.0 {
        0.5
    } else {
        0.0
    }
}

/// Polynomial smooth minimum of width k.
#[inline]
pub(super) fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Rounded box of full size `sz` centred on the origin, corner radius `r`.
pub(super) fn sd_rect(p: [f32; 2], sz: [f32; 2], r: f32) -> f32 {
    let b = [0.5 * sz[0].abs(), 0.5 * sz[1].abs()];
    let r = r.min(b[0].min(b[1])).max(0.0);
    let q = [p[0].abs() - b[0] + r, p[1].abs() - b[1] + r];
    q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0) - r
}

/// Ellipse of full size `sz` centred on the origin. Approximate distance (exact on the axes
/// and on the edge, within a few % nearby), enough for edges and outlines.
pub(super) fn sd_ellipse(p: [f32; 2], sz: [f32; 2]) -> f32 {
    let r = [(0.5 * sz[0].abs()).max(1e-6), (0.5 * sz[1].abs()).max(1e-6)];
    let k0 = (p[0] / r[0]).hypot(p[1] / r[1]);
    let k1 = (p[0] / (r[0] * r[0])).hypot(p[1] / (r[1] * r[1]));
    if k1 > 0.0 {
        k0 * (k0 - 1.0) / k1
    } else {
        -r[0].min(r[1])
    }
}

/// Distance to the segment a-b.
pub(super) fn sd_seg(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (pa, ba) = ([p[0] - a[0], p[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
    let bb = ba[0] * ba[0] + ba[1] * ba[1];
    let h = if bb > 0.0 {
        ((pa[0] * ba[0] + pa[1] * ba[1]) / bb).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pa[0] - ba[0] * h).hypot(pa[1] - ba[1] * h)
}

/// Distance to the quadratic Bézier from `a` to `c`, control point `b`: closest parameter
/// from the roots of the cubic (closed form, in f64), a segment when the curve is straight.
pub(super) fn sd_bez(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    let f = |v: [f32; 2]| [v[0] as f64, v[1] as f64];
    let (p, a0, b0, c0) = (f(p), f(a), f(b), f(c));
    let sub = |u: [f64; 2], v: [f64; 2]| [u[0] - v[0], u[1] - v[1]];
    let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
    let e = sub(b0, a0);
    let g = [a0[0] - 2.0 * b0[0] + c0[0], a0[1] - 2.0 * b0[1] + c0[1]];
    let gg = dot(g, g);
    let scale = dot(e, e).max(dot(sub(c0, a0), sub(c0, a0)));
    if gg <= 1e-10 * scale || gg == 0.0 {
        return sd_seg([p[0] as f32, p[1] as f32], a, c);
    }
    let cc = [2.0 * e[0], 2.0 * e[1]];
    let d = sub(a0, p);
    let kk = 1.0 / gg;
    let kx = kk * dot(e, g);
    let ky = kk * (2.0 * dot(e, e) + dot(d, g)) / 3.0;
    let kz = kk * dot(d, e);
    let pp = ky - kx * kx;
    let q = kx * (2.0 * kx * kx - 3.0 * ky) + kz;
    let h = q * q + 4.0 * pp * pp * pp;
    // squared distance to the point of parameter t (clamped to the curve)
    let at = |t: f64| {
        let t = t.clamp(0.0, 1.0);
        let v = [d[0] + (cc[0] + g[0] * t) * t, d[1] + (cc[1] + g[1] * t) * t];
        dot(v, v)
    };
    let r = if h >= 0.0 {
        let h = h.sqrt();
        let (x0, x1) = ((h - q) * 0.5, (-h - q) * 0.5);
        at(x0.cbrt() + x1.cbrt() - kx)
    } else {
        let z = (-pp).sqrt();
        let v = (q / (pp * z * 2.0)).clamp(-1.0, 1.0).acos() / 3.0;
        let (m, n) = (v.cos(), v.sin() * 3f64.sqrt());
        at((m + m) * z - kx).min(at((-n - m) * z - kx))
    };
    // the end points are always candidates (the clamp may miss them in degenerate cases)
    r.min(dot(d, d)).min(dot(sub(c0, p), sub(c0, p))).sqrt() as f32
}

/// Signed distance to the closed polygon `vs` (even-odd inside, any winding).
pub(super) fn sd_poly(p: [f32; 2], vs: &[[f32; 2]]) -> f32 {
    let mut d = f32::INFINITY;
    let mut inside = false;
    let mut j = vs.len() - 1;
    for (i, vi) in vs.iter().enumerate() {
        let vj = vs[j];
        let e = [vj[0] - vi[0], vj[1] - vi[1]];
        let w = [p[0] - vi[0], p[1] - vi[1]];
        let ee = e[0] * e[0] + e[1] * e[1];
        let h = if ee > 0.0 {
            ((w[0] * e[0] + w[1] * e[1]) / ee).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let b = [w[0] - e[0] * h, w[1] - e[1] * h];
        d = d.min(b[0] * b[0] + b[1] * b[1]);
        // crossing of the horizontal ray toward +x
        if (vi[1] > p[1]) != (vj[1] > p[1]) && p[0] < vi[0] + e[0] * (p[1] - vi[1]) / e[1] {
            inside = !inside;
        }
        j = i;
    }
    let d = d.sqrt();
    if inside {
        -d
    } else {
        d
    }
}

/// Star of `n` points, outer radius `r`, inner radius `r * inner`, a point toward -y.
pub(super) fn sd_star(p: [f32; 2], r: f32, n: f32, inner: f32) -> f32 {
    let half = std::f32::consts::PI / n;
    // angle from the point axis (-y), folded into [0, half] by symmetry
    let ang = p[0].atan2(-p[1]);
    let t = (ang - 2.0 * half * (ang / (2.0 * half)).round()).abs();
    let rho = p[0].hypot(p[1]);
    let (s, c) = t.sin_cos();
    let q = [rho * c, rho * s];
    // edge from the point (r, 0) to the inner corner
    let (hs, hc) = half.sin_cos();
    let a = [r, 0.0];
    let e = [r * inner * hc - r, r * inner * hs];
    let w = [q[0] - a[0], q[1] - a[1]];
    let ee = e[0] * e[0] + e[1] * e[1];
    let h = if ee > 0.0 {
        ((w[0] * e[0] + w[1] * e[1]) / ee).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dist = (w[0] - e[0] * h).hypot(w[1] - e[1] * h);
    // the origin side of the edge is inside (r > 0)
    if e[0] * w[1] - e[1] * w[0] > 0.0 {
        -dist
    } else {
        dist
    }
}

/// 0..1 mask of a text: distance to the nearest stroke, smoothed over ~1 pixel.
/// Ink coverage of text `t` at the pixel, and its cap height as a fraction of the image side
/// (+inf without ink).
pub(super) fn text_mask(t: &TextN, x: &Ctx) -> (f32, f32) {
    let f = font::font();
    let mut num = [(0u16, 0.0f32); 9];
    let (items, w): (&[font::Placed], f32) = match &t.src {
        TextSrc::Fixed(items, w) => (items, *w),
        TextSrc::Pick(i, opts) => {
            let o = &opts[sel_idx(ev(i, x)[0], opts.len())];
            (&o.0, o.1)
        }
        TextSrc::Num(n) => {
            // rounded integer, digits placed on the stack
            let v = ev(n, x)[0];
            if !v.is_finite() {
                return (0.0, f32::INFINITY);
            }
            let i = (v.round() as i64).clamp(-9_999_999, 99_999_999);
            let mut digs = [0u16; 9];
            let mut nd = 0;
            let mut m = i.unsigned_abs();
            loop {
                digs[nd] = f.digits[(m % 10) as usize];
                nd += 1;
                m /= 10;
                if m == 0 {
                    break;
                }
            }
            if i < 0 {
                digs[nd] = f.minus;
                nd += 1;
            }
            let mut w = 0.0;
            for (k, it) in num[..nd].iter_mut().enumerate() {
                let g = digs[nd - 1 - k];
                *it = (g, w);
                w += f.glyphs[g as usize].w + t.gap;
            }
            (&num[..nd], w - t.gap)
        }
    };
    // textd far from any ink: this cap, in units of p (one cap height of the text)
    let far = |k: f32| if k > 0.0 { font::CAP / k } else { 1.0 };
    let none = |k: f32| (if t.dist { far(k) } else { 0.0 }, f32::INFINITY);
    if items.is_empty() {
        return none(t.k);
    }
    let cs = match &t.rot {
        Some(r) => {
            let r = ev(r, x)[0].to_radians();
            [r.cos(), r.sin()]
        }
        None => t.cs,
    };
    let mut k = t.k;
    if let Some((fit, fw)) = &t.fit {
        // bounding box of the rotated text (strokes included) scaled into the `fit` box
        let v = ev(fit, x);
        let (bw, bh) = (v[0].abs() * t.aspect, bc(&v, *fw, 1).abs());
        let (tw, th) = (w.max(t.fit_w) + 2.0 * t.hw, font::CAP + 2.0 * t.hw);
        let (c, s) = (cs[0].abs(), cs[1].abs());
        let kf = ((tw * c + th * s) / bw).max((tw * s + th * c) / bh);
        if !kf.is_finite() {
            return none(t.k);
        }
        k = k.max(kf);
    }
    let (p, a) = (ev(&t.p, x), ev(&t.at, x));
    // text frame: aspect, then inverse rotation, y up, font units
    let (dx, dy) = ((p[0] - a[0]) * t.aspect, a[1] - p[1]);
    let gy = (cs[0] * dy - cs[1] * dx) * k + 0.5 * font::CAP;
    let px = k * t.px / x.res as f32;
    // textd looks one cap height around the ink (outlines, glows), text one pixel
    let reach = t.hw + if t.dist { font::CAP } else { px };
    if !(font::Y_MIN - reach..=font::Y_MAX + reach).contains(&gy) {
        return none(k);
    }
    let gx = (cs[0] * dx + cs[1] * dy) * k - t.slant * (gy - 0.5 * font::CAP)
        + 0.5 * w * (t.align + 1.0);
    if gx < -reach - 2.0 || gx > w + reach + 2.0 {
        return none(k);
    }
    let d = f.dist(items, gx, gy, reach);
    let m = (0.5 + (t.hw - d) / px).clamp(0.0, 1.0);
    if t.dist {
        let frac = if m > 0.0 {
            font::CAP / (k * t.px)
        } else {
            f32::INFINITY
        };
        return (((d - t.hw) / k).min(far(k)), frac);
    }
    // cap height / image side
    let frac = if m > 0.0 {
        font::CAP / (k * t.px)
    } else {
        f32::INFINITY
    };
    (m, frac)
}
