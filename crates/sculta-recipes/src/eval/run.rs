//! Per-sample evaluation of the compiled tree.
use super::{
    cover, noise, sd_bez, sd_ellipse, sd_poly, sd_rect, sd_seg, sd_star, sel_idx, smin, smooth01,
    text_mask, At, Cell, Compiled, Coord, Sd, SdN, AUTO_SOFT, BRICKS, F1, F2, F3, N, NK, V, Z,
};

// ---------------------------------------------------------------- evaluation

pub struct Buf {
    pub res: usize,
    pub ch: usize,
    pub data: Vec<f32>,
    /// Smallest text cap height (fraction of the image side) blurred into the buffer, +inf if
    /// none: reading the buffer carries it like a variable (see [`Ctx::ink`]).
    pub text: f32,
}

impl Buf {
    pub(super) fn sample(&self, uv: [f32; 2], tile: [bool; 2]) -> V {
        let r = self.res as f32;
        let (fx, fy) = (uv[0] * r - 0.5, uv[1] * r - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let n = self.res as i32;
        let idx = |x: i32, y: i32| -> usize {
            let w = |v: i32, t: bool| {
                if t {
                    v.rem_euclid(n)
                } else {
                    v.clamp(0, n - 1)
                }
            };
            let (x, y) = (w(x, tile[0]), w(y, tile[1]));
            (y as usize * self.res + x as usize) * self.ch
        };
        let (x0, y0) = (x0 as i32, y0 as i32);
        let (a, b, c, d) = (
            idx(x0, y0),
            idx(x0 + 1, y0),
            idx(x0, y0 + 1),
            idx(x0 + 1, y0 + 1),
        );
        let mut o = Z;
        for (k, ok) in o[..self.ch].iter_mut().enumerate() {
            let top = self.data[a + k] * (1.0 - tx) + self.data[b + k] * tx;
            let bot = self.data[c + k] * (1.0 - tx) + self.data[d + k] * tx;
            *ok = top * (1.0 - ty) + bot * ty;
        }
        o
    }
}

pub struct Ctx<'a> {
    pub uv: [f32; 2],
    pub px: [u32; 2],
    pub slots: &'a [Cell<V>],
    pub blurs: &'a [Buf],
    pub res: u32,
    /// Axes that wrap (u, v).
    pub tile: [bool; 2],
    /// Mesh inputs of the sample (zeros outside a surface bake).
    pub mesh: &'a [f32; super::MESH_W],
    /// Smallest cap height (fraction of the image side) of the text whose ink the expression
    /// being evaluated can show, +inf if none. Text multiplied by 0, or on the unused side of
    /// a `mix`, is dropped, so a masked-out label does not trip the legibility guard.
    pub ink: &'a Cell<f32>,
    /// Same, per slot, for the value each variable holds (read like the slot).
    pub taint: &'a [Cell<f32>],
    /// On-demand slots (see [`Compiled::lazy`]); `None` while folding constants.
    pub lazy: Option<Lazy<'a>>,
}

/// State of the on-demand slots of one sample: a slot is computed when `done` holds the
/// current `pass` (each evaluation pass over a sample has its own number).
#[derive(Clone, Copy)]
pub struct Lazy<'a> {
    pub c: &'a Compiled,
    pub done: &'a [Cell<u32>],
    pub pass: u32,
}

/// Computes on-demand slot `i` for the current pass, like its statement would in order.
#[cold]
pub(super) fn force<const T: bool>(i: usize, l: Lazy, x: &Ctx) {
    let k = l.c.slot_stmt[i] as usize;
    let node = &l.c.stmts[k].1;
    if T && l.c.stmt_text[k] {
        let (v, t) = ev_ink(node, x);
        x.slots[i].set(v);
        x.taint[i].set(t);
    } else {
        x.slots[i].set(ev(node, x));
        x.taint[i].set(f32::INFINITY);
    }
    l.done[i].set(l.pass);
}

/// Evaluates `n` and returns its value with the smallest text it shows (see [`Ctx::ink`]),
/// leaving `x.ink` as it was.
pub(super) fn ev_ink(n: &N, x: &Ctx) -> (V, f32) {
    let outer = x.ink.replace(f32::INFINITY);
    let v = ev_t::<true>(n, x);
    (v, x.ink.replace(outer))
}

/// Adds `t` to the text shown by the expression being evaluated.
pub(super) fn show(x: &Ctx, t: f32) {
    if t < x.ink.get() {
        x.ink.set(t);
    }
}

/// Components `0..w` of `v` (broadcast width `wv`) are all exactly `k`.
pub(super) fn all_eq(v: &V, wv: u8, w: u8, k: f32) -> bool {
    (0..w as usize).all(|i| bc(v, wv, i) == k)
}

#[inline]
pub(super) fn bc(v: &V, w: u8, i: usize) -> f32 {
    v[if w == 1 { 0 } else { i }]
}

pub(super) fn coord(c: &Coord, x: &Ctx) -> (f32, f32) {
    let p = ev(&c.p, x);
    let y = if c.pw == 1 { 0.0 } else { p[1] };
    (p[0] * c.sc[0], y * c.sc[1])
}

/// Value of `n` at the pixel.
pub fn ev(n: &N, x: &Ctx) -> V {
    ev_t::<false>(n, x)
}

/// Value of `n` at the pixel, adding the text it shows to `x.ink` (see [`Ctx::ink`]).
pub fn ev_text(n: &N, x: &Ctx) -> V {
    ev_t::<true>(n, x)
}

/// Value of `n`; with `T`, tracks the text it shows in `x.ink` (see [`Ctx::ink`]). Without,
/// `x.ink` only notes the text drawn, visible or not: the render then knows whether a sample
/// needs the tracking pass. Only statements that may show text are tracked
/// (see [`Compiled::stmt_text`]).
pub(super) fn ev_t<const T: bool>(n: &N, x: &Ctx) -> V {
    match n {
        N::Const(v) => *v,
        N::Slot(s) => {
            let i = *s as usize;
            if let Some(l) = x.lazy {
                if l.c.lazy[i] && l.done[i].get() != l.pass {
                    force::<T>(i, l, x);
                }
            }
            if T {
                show(x, x.taint[i].get());
            }
            x.slots[i].get()
        }
        N::Uv => {
            let mut o = Z;
            o[0] = x.uv[0];
            o[1] = x.uv[1];
            o
        }
        N::Mesh(off, w) => {
            let mut o = Z;
            let k = *off as usize;
            o[..*w as usize].copy_from_slice(&x.mesh[k..k + *w as usize]);
            o
        }
        N::Pos(s) => {
            let mut o = Z;
            o[0] = x.uv[0] * s;
            o[1] = x.uv[1] * s;
            o
        }
        N::Un(f, a, w) => {
            let a = ev_t::<T>(a, x);
            let mut o = Z;
            for i in 0..*w as usize {
                let v = a[i];
                o[i] = match f {
                    F1::Fract => v - v.floor(),
                    F1::Floor => v.floor(),
                    F1::Round => (v + 0.5).floor(),
                    F1::Abs => v.abs(),
                    F1::Sin => v.sin(),
                    F1::Cos => v.cos(),
                    F1::Sqrt => v.max(0.0).sqrt(),
                    // finite: exp(88) is the last f32
                    F1::Exp => v.min(80.0).exp(),
                    F1::Neg => -v,
                    F1::Sign => {
                        if v > 0.0 {
                            1.0
                        } else if v < 0.0 {
                            -1.0
                        } else {
                            0.0
                        }
                    }
                };
            }
            o
        }
        N::Bi(F2::Mul, a, b, wa, wb, w) if T => {
            // a factor that is 0 hides the text drawn by the other one
            let ((a, ta), (b, tb)) = (ev_ink(a, x), ev_ink(b, x));
            if !all_eq(&b, *wb, *w, 0.0) {
                show(x, ta);
            }
            if !all_eq(&a, *wa, *w, 0.0) {
                show(x, tb);
            }
            let mut o = Z;
            for (i, oi) in o[..*w as usize].iter_mut().enumerate() {
                *oi = bc(&a, *wa, i) * bc(&b, *wb, i);
            }
            o
        }
        N::Bi(f, a, b, wa, wb, w) => {
            let (a, b) = (ev_t::<T>(a, x), ev_t::<T>(b, x));
            let mut o = Z;
            for (i, oi) in o[..*w as usize].iter_mut().enumerate() {
                let (p, q) = (bc(&a, *wa, i), bc(&b, *wb, i));
                *oi = match f {
                    F2::Add => p + q,
                    F2::Sub => p - q,
                    F2::Mul => p * q,
                    F2::Div => {
                        if q == 0.0 {
                            0.0
                        } else {
                            p / q
                        }
                    }
                    // integer exponent: exact sign ((-2)^3 = -8); otherwise base clamped to 0
                    F2::Pow if q.fract() == 0.0 && q.abs() <= 64.0 => p.powi(q as i32),
                    F2::Pow => p.max(0.0).powf(q),
                    F2::Lt => (p < q) as u8 as f32,
                    F2::Gt => (p > q) as u8 as f32,
                    F2::Le => (p <= q) as u8 as f32,
                    F2::Ge => (p >= q) as u8 as f32,
                    F2::Min => p.min(q),
                    F2::Max => p.max(q),
                    F2::Step => (q >= p) as u8 as f32,
                    F2::Atan2 => p.atan2(q),
                    F2::Mod => {
                        if q == 0.0 {
                            0.0
                        } else {
                            p - q * (p / q).floor()
                        }
                    }
                    F2::Poster => {
                        let n = q.max(2.0) - 1.0;
                        (p.clamp(0.0, 1.0) * n).round() / n
                    }
                };
            }
            o
        }
        N::Tri(F3::Mix, args, ws, w) if T => {
            // mix(a, b, t): t = 0 hides b, t = 1 hides a, a = b hides t
            let ((a, ta), (b, tb), (t, tt)) = (
                ev_ink(&args[0], x),
                ev_ink(&args[1], x),
                ev_ink(&args[2], x),
            );
            let mut o = Z;
            let mut same = true;
            for (i, oi) in o[..*w as usize].iter_mut().enumerate() {
                let (p, q, r) = (bc(&a, ws[0], i), bc(&b, ws[1], i), bc(&t, ws[2], i));
                same &= p == q;
                *oi = p + (q - p) * r;
            }
            if !all_eq(&t, ws[2], *w, 1.0) {
                show(x, ta);
            }
            if !all_eq(&t, ws[2], *w, 0.0) {
                show(x, tb);
            }
            if !same {
                show(x, tt);
            }
            o
        }
        N::Tri(f, args, ws, w) => {
            let (a, b, c) = (
                ev_t::<T>(&args[0], x),
                ev_t::<T>(&args[1], x),
                ev_t::<T>(&args[2], x),
            );
            let mut o = Z;
            for (i, oi) in o[..*w as usize].iter_mut().enumerate() {
                let (p, q, r) = (bc(&a, ws[0], i), bc(&b, ws[1], i), bc(&c, ws[2], i));
                *oi = match f {
                    F3::Mix => p + (q - p) * r,
                    F3::Clamp => p.max(q).min(r),
                    F3::Smooth => {
                        let t = if r == q {
                            (r >= q) as u8 as f32
                        } else {
                            ((r - p) / (q - p)).clamp(0.0, 1.0)
                        };
                        let t = if q == p { (r >= p) as u8 as f32 } else { t };
                        t * t * (3.0 - 2.0 * t)
                    }
                };
            }
            o
        }
        N::Gather(parts) => {
            let mut o = Z;
            let mut k = 0;
            for (p, w) in parts {
                let v = ev_t::<T>(p, x);
                for &vi in &v[..*w as usize] {
                    if k < 8 {
                        o[k] = vi;
                    }
                    k += 1;
                }
            }
            o
        }
        N::Swz(a, idx, w) => {
            let a = ev_t::<T>(a, x);
            let mut o = Z;
            for i in 0..*w as usize {
                o[i] = a[idx[i] as usize];
            }
            o
        }
        N::Length(a, w) => {
            let a = ev_t::<T>(a, x);
            let mut o = Z;
            o[0] = (0..*w as usize).map(|i| a[i] * a[i]).sum::<f32>().sqrt();
            o
        }
        N::Dot(a, b, w) => {
            let (a, b) = (ev_t::<T>(a, x), ev_t::<T>(b, x));
            let mut o = Z;
            o[0] = (0..*w as usize).map(|i| a[i] * b[i]).sum();
            o
        }
        N::Lum(a) => {
            let a = ev_t::<T>(a, x);
            let mut o = Z;
            o[0] = 0.2126 * a[0] + 0.7152 * a[1] + 0.0722 * a[2];
            o
        }
        N::Hash(a, w, s) => {
            let a = ev_t::<T>(a, x);
            let mut h = *s;
            for ai in &a[..*w as usize] {
                h = noise::hash_u32(h ^ ai.to_bits());
            }
            let mut o = Z;
            o[0] = noise::u01(h);
            o
        }
        N::Noise(c, k, oct, gain, lac, s) if c.pw == 3 => {
            let p = ev(&c.p, x);
            let p = [p[0], p[1], p[2]];
            let mut o = Z;
            o[0] = match k {
                NK::Value => noise::value3(p, *s),
                NK::Perlin => noise::perlin3(p, *s),
                NK::Fbm => noise::fbm3(p, *s, *oct, *gain, *lac),
                NK::Ridged => noise::ridged3(p, *s, *oct, *gain, *lac),
            };
            o
        }
        N::Noise(c, k, oct, gain, lac, s) => {
            let (px, py) = coord(c, x);
            let mut o = Z;
            o[0] = match k {
                NK::Value => noise::value(px, py, c.per, *s),
                NK::Perlin => noise::perlin(px, py, c.per, *s),
                NK::Fbm => noise::fbm(px, py, c.per, *s, *oct, *gain, *lac),
                NK::Ridged => noise::ridged(px, py, c.per, *s, *oct, *gain, *lac),
            };
            o
        }
        N::Brick(c, b, k, s) if c.pw == 3 => {
            let p = ev(&c.p, x);
            let nm = ev(&N::Mesh(3, 3), x);
            let mut o = Z;
            if BRICKS[*b as usize].name == "voronoi" {
                let v = noise::voronoi3([p[0], p[1], p[2]], *s, k[0]);
                o[..7].copy_from_slice(&[v.f1, v.f2, v.edge, v.id, v.cx, v.cy, v.vtx]);
                return o;
            }
            crate::brick::rosettes3(
                &BRICKS[*b as usize],
                [p[0], p[1], p[2]],
                [nm[0], nm[1], nm[2]],
                k,
                *s,
                &mut o,
            );
            o
        }
        N::Brick(c, b, k, s) => {
            let (px, py) = coord(c, x);
            let mut o = Z;
            let at = At {
                x: px,
                y: py,
                c,
                seed: *s,
            };
            (BRICKS[*b as usize].eval)(&at, k, &mut o);
            o
        }
        N::Warp(c, amount, oct, fq, s) => {
            let p = ev_t::<T>(&c.p, x);
            let (qx, qy) = (p[0] * c.sc[0] * fq, p[1] * c.sc[1] * fq);
            let per = [c.per[0] * *fq as i32, c.per[1] * *fq as i32];
            let dx = noise::fbm(qx, qy, per, *s, *oct, 0.5, 2.0) - 0.5;
            let dy = noise::fbm(qx, qy, per, s.wrapping_add(0x9e37), *oct, 0.5, 2.0) - 0.5;
            let mut o = Z;
            o[0] = p[0] + dx * 2.0 * amount;
            o[1] = p[1] + dy * 2.0 * amount;
            o
        }
        N::Stripes(a, w, soft) => {
            let a = ev_t::<T>(a, x);
            let mut o = Z;
            o[0] = noise::stripes(a[0], *w, *soft);
            o
        }
        N::Bayer(c) => {
            let mut o = Z;
            o[0] = noise::bayer(x.px[0] / c, x.px[1] / c);
            o
        }
        N::Gauss(s) => {
            let mut o = Z;
            o[0] = noise::gauss(x.px[0], x.px[1], *s);
            o
        }
        N::Blur(k, _) => {
            let b = &x.blurs[*k as usize];
            if T {
                show(x, b.text);
            }
            b.sample(x.uv, x.tile)
        }
        N::Sel(i, opts, w) => {
            let (n, wn) = &opts[sel_idx(ev_t::<T>(i, x)[0], opts.len())];
            let v = ev_t::<T>(n, x);
            if *wn == 1 && *w > 1 {
                let mut o = Z;
                o[..*w as usize].fill(v[0]);
                o
            } else {
                v
            }
        }
        N::Sd(s) => ev_sd::<T>(s, x),
        N::Text(t) => {
            let mut o = Z;
            let (m, frac) = text_mask(t, x);
            show(x, frac);
            o[0] = m;
            o
        }
    }
}

/// Vector drawing: arguments evaluated on the stack, no allocation.
pub(super) fn ev_sd<const T: bool>(s: &SdN, x: &Ctx) -> V {
    let mut a = [Z; 4];
    for (ai, n) in a.iter_mut().zip(s.a.iter()) {
        *ai = ev_t::<T>(n, x);
    }
    let v2 = |v: &V| [v[0], v[1]];
    let mut o = Z;
    // edge softness of fill/stroke: explicit, else one pixel in units of d (smoothstep over
    // ±1 px: 10% to 90% over 1.2 px)
    let soft = || s.soft.unwrap_or(AUTO_SOFT * s.px / x.res as f32);
    o[0] = match &s.f {
        Sd::Circle => a[0][0].hypot(a[0][1]) - a[1][0],
        Sd::Rect => {
            let sz = [a[1][0], bc(&a[1], s.w[1], 1)];
            sd_rect(v2(&a[0]), sz, a[2][0])
        }
        Sd::Ellipse => sd_ellipse(v2(&a[0]), [a[1][0], bc(&a[1], s.w[1], 1)]),
        Sd::Seg => sd_seg(v2(&a[0]), v2(&a[1]), v2(&a[2])),
        Sd::Bez => sd_bez(v2(&a[0]), v2(&a[1]), v2(&a[2]), v2(&a[3])),
        Sd::Star(n, inner) => sd_star(v2(&a[0]), a[1][0], *n, *inner),
        Sd::Poly(vs) => sd_poly(v2(&a[0]), vs),
        Sd::Smin(k) => smin(a[0][0], a[1][0], *k),
        Sd::Rot => {
            let (sn, c) = a[1][0].to_radians().sin_cos();
            let (px, py) = (a[0][0], a[0][1]);
            o[1] = sn * px + c * py;
            c * px - sn * py
        }
        Sd::Radial(n) => {
            let (px, py) = (a[0][0], a[0][1]);
            // angle from the sector axis -y ("up" when p runs like uv), toward +x
            let ang = px.atan2(-py);
            let w = std::f32::consts::TAU / n;
            let t = ang - w * (ang / w).round();
            let r = px.hypot(py);
            let (sn, c) = t.sin_cos();
            o[1] = -r * c;
            r * sn
        }
        Sd::Fill => cover(a[0][0], soft()),
        Sd::Stroke => cover(a[0][0].abs() - 0.5 * a[1][0].abs(), soft()),
        Sd::Bevel => smooth01(-a[0][0] / a[1][0].abs()),
        Sd::Glow => 1.0 - smooth01(a[0][0] / a[1][0].abs()),
    };
    o
}
