//! Builtin arguments (positional or named, typed, constant) and the shapes.
use super::{
    konst, lin_sc, sc1, sc2, suggest, BlurPass, Cx, Error, Expr, Lin, Sd, SdN, Ty, F1, LZ,
    MAX_PASSES, MAX_POLY, N, R, Z,
};

impl Cx {
    /// Arguments of `fname` by name (`names`, the first `req` required), positional or named.
    pub(super) fn bind_args<'e>(
        &self,
        fname: &str,
        pos: &'e [Expr],
        named: &'e [(String, Expr)],
        names: &[&str],
        req: usize,
    ) -> Result<Vec<Option<&'e Expr>>, Error> {
        let sig = || {
            let a: Vec<String> = names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    if i < req {
                        n.to_string()
                    } else {
                        format!("{n}=")
                    }
                })
                .collect();
            format!("{fname}({})", a.join(", "))
        };
        if pos.len() > names.len() {
            return self.e(format!(
                "{fname}: too many arguments ({} max: {})",
                names.len(),
                sig()
            ));
        }
        let mut v: Vec<Option<&Expr>> = names.iter().map(|_| None).collect();
        for (i, e) in pos.iter().enumerate() {
            v[i] = Some(e);
        }
        for (n, e) in named {
            let Some(i) = names.iter().position(|x| x == n) else {
                return self.e(format!(
                    "{fname}: unknown argument '{n}'{} (valid: {})",
                    suggest(n, names.iter().copied()),
                    names.join(", ")
                ));
            };
            if v[i].is_some() {
                return self.e(format!("{fname}: argument '{n}' given twice"));
            }
            v[i] = Some(e);
        }
        if let Some(i) = v[..req].iter().position(|x| x.is_none()) {
            return self.e(format!(
                "{fname}: missing argument '{}' ({})",
                names[i],
                sig()
            ));
        }
        Ok(v)
    }

    /// Compiles a float (`vec2` false) or vec2 argument.
    pub(super) fn typed(&mut self, fname: &str, what: &str, e: &Expr, vec2: bool) -> R {
        let r = self.num(e, fname)?;
        let want = if vec2 { Ty::V2 } else { Ty::F };
        if r.1 != want {
            return self.e(format!(
                "{fname}: '{what}' must be a {}, got {}",
                want.name(),
                r.1.name()
            ));
        }
        Ok(r)
    }

    /// Constant float argument (`dflt` when absent).
    pub(super) fn konst_arg(
        &mut self,
        fname: &str,
        what: &str,
        e: Option<&Expr>,
        dflt: f32,
    ) -> Result<f32, Error> {
        let Some(e) = e else { return Ok(dflt) };
        let (n, t, _) = self.num(e, fname)?;
        match (konst(&n), t) {
            (Some(k), Ty::F) if k[0].is_finite() => Ok(k[0]),
            _ => self.e(format!(
                "{fname}: '{what}' must be a constant number (number, param, rand(), pick())"
            )),
        }
    }

    /// Vector drawing ([`SHAPES`]): signed distances in units of `p` (negative inside), their
    /// combinations, coordinate transforms and masks. Each distance carries its scale (units
    /// of d per uv unit, row 2 of its Lin, see `sc1`) so that `fill`/`stroke` antialias over
    /// about one pixel whatever the scaling of `p`.
    pub(super) fn shape(&mut self, name: &str, pos: &[Expr], named: &[(String, Expr)]) -> R {
        if name == "textd" {
            return self.text(pos, named, true);
        }
        if name == "sign" || name == "grad" {
            if let Some((n, _)) = named.first() {
                return self.e(format!("{name} has no named argument '{n}'"));
            }
            self.argc(name, pos, 1, 1)?;
            let (a, t, _) = self.num(&pos[0], name)?;
            if name == "sign" {
                return self.fold(N::Un(F1::Sign, Box::new(a), t.w()), t, LZ);
            }
            if t != Ty::F {
                return self.e(format!(
                    "grad expects a float (a distance or a height), got {}",
                    t.name()
                ));
            }
            // like blur: a pass renders the value over the whole image, then its gradient
            if self.mesh {
                return self.e("grad() cannot be combined with the mesh inputs (wpos, n, ...)");
            }
            if self.blurs.len() >= MAX_PASSES {
                return self.e(format!(
                    "too many blur/grad passes ({MAX_PASSES} max per texture)"
                ));
            }
            let k = self.blurs.len() as u16;
            self.blurs.push(BlurPass {
                stmt: self.out.len(),
                node: a,
                w: 1,
                radius: 0.0,
                grad: true,
                dist: false,
                shadow: None,
            });
            return Ok((N::Blur(k, 2), Ty::V2, LZ));
        }
        let one = |v: f32| {
            let mut c = Z;
            c[0] = v;
            N::Const(c)
        };
        // footprint of the coordinate: units of p per uv unit (largest axis), 1 when unknown
        let foot = |l: &Lin| {
            let s = sc2(l);
            let m = s[0].max(s[1]);
            if m > 0.0 && m.is_finite() {
                m
            } else {
                1.0
            }
        };
        let node = |f: Sd, a: Vec<(N, u8)>, soft: Option<f32>, px: f32| {
            let mut w = [0u8; 4];
            for (i, x) in a.iter().enumerate() {
                w[i] = x.1;
            }
            N::Sd(Box::new(SdN {
                f,
                a: a.into_iter().map(|x| x.0).collect(),
                w,
                soft,
                px,
            }))
        };
        let dist = |px: f32| lin_sc([px, 0.0]);
        if name == "poly" {
            if let Some((n, _)) = named.first() {
                return self.e(format!(
                    "poly has no named argument '{n}' (poly(p, v1, v2, v3, ...))"
                ));
            }
            if pos.is_empty() {
                return self
                    .e("poly(p, v1, v2, v3, ...) expects a coordinate and 3 or more vertices");
            }
            let nv = pos.len() - 1;
            if !(3..=MAX_POLY).contains(&nv) {
                return self.e(format!(
                    "poly expects 3 to {MAX_POLY} vertices after the coordinate, got {nv}"
                ));
            }
            let (p, _, lp) = self.typed(name, "p", &pos[0], true)?;
            let mut vs = Vec::with_capacity(nv);
            for (i, e) in pos[1..].iter().enumerate() {
                let (n, t, _) = self.num(e, name)?;
                match (konst(&n), t) {
                    (Some(k), Ty::V2) if k[0].is_finite() && k[1].is_finite() => {
                        vs.push([k[0], k[1]])
                    }
                    _ => {
                        return self.e(format!(
                            "poly: vertex {} must be a constant vec2 (e.g. vec(0.1, -0.2)), got {}",
                            i + 1,
                            if t == Ty::V2 {
                                "a per-pixel value".to_string()
                            } else {
                                format!("a {}", t.name())
                            }
                        ));
                    }
                }
            }
            let px = foot(&lp);
            let n = node(Sd::Poly(vs.into_boxed_slice()), vec![(p, 2)], None, 0.0);
            return self.fold(n, Ty::F, dist(px));
        }
        let names: &[&str] = match name {
            "circle" => &["p", "r"],
            "rect" => &["p", "size", "r"],
            "ellipse" => &["p", "size"],
            "seg" => &["p", "a", "b"],
            "bez" => &["p", "a", "b", "c"],
            "star" => &["p", "r", "n", "inner"],
            "smin" => &["a", "b", "k"],
            "rot" => &["p", "deg"],
            "radial" => &["p", "n"],
            "fill" => &["d", "soft"],
            "stroke" => &["d", "w", "soft"],
            "bevel" => &["d", "w"],
            _ => &["d", "r"],
        };
        let req = match name {
            "fill" => 1,
            "rect" | "star" | "smin" | "stroke" => 2,
            _ => names.len(),
        };
        let args = self.bind_args(name, pos, named, names, req)?;
        match name {
            "circle" | "rect" | "ellipse" | "seg" | "bez" | "star" => {
                let (p, _, lp) = self.typed(name, "p", args[0].unwrap(), true)?;
                let px = foot(&lp);
                let mut a = vec![(p, 2u8)];
                let f = match name {
                    "circle" | "star" => {
                        let (r, ..) = self.typed(name, "r", args[1].unwrap(), false)?;
                        a.push((r, 1));
                        if name == "circle" {
                            Sd::Circle
                        } else {
                            let n = self.konst_arg(name, "n", args[2], 5.0)?;
                            let inner = self.konst_arg(name, "inner", args[3], 0.5)?;
                            if !(2.0..=64.0).contains(&n.round()) {
                                return self
                                    .e(format!("star: 'n' must be 2 to 64 points, got {n}"));
                            }
                            Sd::Star(n.round(), inner.clamp(0.0, 1.0))
                        }
                    }
                    "rect" | "ellipse" => {
                        let (sz, tz, _) = self.num(args[1].unwrap(), name)?;
                        if !matches!(tz, Ty::F | Ty::V2) {
                            return self.e(format!(
                                "{name}: 'size' must be a vec2 (width, height) or a float, got {}",
                                tz.name()
                            ));
                        }
                        a.push((sz, tz.w()));
                        if name == "ellipse" {
                            Sd::Ellipse
                        } else {
                            let r = match args[2] {
                                Some(e) => self.typed(name, "r", e, false)?.0,
                                None => one(0.0),
                            };
                            a.push((r, 1));
                            Sd::Rect
                        }
                    }
                    _ => {
                        for (k, e) in args[1..].iter().enumerate() {
                            let (v, ..) = self.typed(name, names[k + 1], e.unwrap(), true)?;
                            a.push((v, 2));
                        }
                        if name == "seg" {
                            Sd::Seg
                        } else {
                            Sd::Bez
                        }
                    }
                };
                self.fold(node(f, a, None, 0.0), Ty::F, dist(px))
            }
            "smin" => {
                let (a, _, la) = self.typed(name, "a", args[0].unwrap(), false)?;
                let (b, _, lb) = self.typed(name, "b", args[1].unwrap(), false)?;
                let k = self.konst_arg(name, "k", args[2], 0.05)?;
                let px = sc1(&la).max(sc1(&lb));
                self.fold(
                    node(Sd::Smin(k.max(0.0)), vec![(a, 1), (b, 1)], None, 0.0),
                    Ty::F,
                    dist(px),
                )
            }
            "rot" => {
                let (p, _, lp) = self.typed(name, "p", args[0].unwrap(), true)?;
                let (mut d, _, _) = self.typed(name, "deg", args[1].unwrap(), false)?;
                let m = foot(&lp);
                // with `tile`, a turned coordinate repeats only at atan(q/m): snap to the nearest
                if let (true, Some(k)) = (self.tile && lp[0] != [0.0; 2], konst(&d)) {
                    // the turned rows (stretched coordinates too) must still repeat
                    let rows = |deg: f32| {
                        let (s, c) = deg.to_radians().sin_cos();
                        [0, 1].map(|j| {
                            [c * lp[0][j] - s * lp[1][j], s * lp[0][j] + c * lp[1][j]]
                        })
                    };
                    let ok = |deg: f32| {
                        let r = rows(deg);
                        (0..2).all(|i| match super::tile_fit([r[0][i], r[1][i]], 1) {
                            Ok(Some((f, _))) => (0.75..=1.34).contains(&f),
                            Ok(None) => true,
                            Err(_) => false,
                        })
                    };
                    // at a low frequency (rot(pos, a) before a stretch) few angles keep it:
                    // then any angle that repeats, the later scaling snaps the frequency
                    let repeats = |deg: f32| {
                        let r = rows(deg);
                        (0..2).all(|i| super::tile_fit([r[0][i], r[1][i]], 1).is_ok())
                    };
                    let to = if ok(k[0]) {
                        k[0]
                    } else {
                        let near = tile_angle(k[0], ok);
                        if (near - k[0]).abs() <= 10.0 { near } else { tile_angle(k[0], repeats) }
                    };
                    if (to - k[0]).abs() > 1e-3 {
                        let msg = format!(
                            "line {}: rot: with `tile`, {}° turns to {to:.1}° (repeats seamlessly)",
                            self.line, k[0]
                        );
                        if !self.warn.contains(&msg) {
                            self.warn.push(msg);
                        }
                        let mut v = k;
                        v[0] = to;
                        d = N::Const(v);
                    }
                }
                // constant angle: still linear (derivatives rotated)
                let nl = match konst(&d) {
                    Some(k) => {
                        let (s, c) = k[0].to_radians().sin_cos();
                        let (r0, r1) = (lp[0], lp[1]);
                        [
                            [c * r0[0] - s * r1[0], c * r0[1] - s * r1[1]],
                            [s * r0[0] + c * r1[0], s * r0[1] + c * r1[1]],
                            [m, m],
                        ]
                    }
                    None => lin_sc([m, m]),
                };
                self.fold(node(Sd::Rot, vec![(p, 2), (d, 1)], None, 0.0), Ty::V2, nl)
            }
            "radial" => {
                let (p, _, lp) = self.typed(name, "p", args[0].unwrap(), true)?;
                let n = self.konst_arg(name, "n", args[1], 1.0)?.round();
                if !(1.0..=4096.0).contains(&n) {
                    return self.e(format!("radial: 'n' must be 1 to 4096 sectors, got {n}"));
                }
                let m = foot(&lp);
                self.fold(
                    node(Sd::Radial(n), vec![(p, 2)], None, 0.0),
                    Ty::V2,
                    lin_sc([m, m]),
                )
            }
            _ => {
                // masks of a distance d: fill, stroke, bevel, glow
                let (d, _, ld) = self.typed(name, "d", args[0].unwrap(), false)?;
                let px = foot(&lin_sc([sc1(&ld), 0.0]));
                let mut a = vec![(d, 1u8)];
                let (f, soft_at) = match name {
                    "fill" => (Sd::Fill, 1),
                    "stroke" => (Sd::Stroke, 2),
                    "bevel" => (Sd::Bevel, 9),
                    _ => (Sd::Glow, 9),
                };
                if name != "fill" {
                    let (w, ..) = self.typed(name, names[1], args[1].unwrap(), false)?;
                    a.push((w, 1));
                }
                let soft = match args.get(soft_at).copied().flatten() {
                    Some(e) => Some(self.konst_arg(name, "soft", Some(e), 0.0)?.max(0.0)),
                    None => None,
                };
                self.fold(node(f, a, soft, px), Ty::F, LZ)
            }
        }
    }
}

pub(super) fn sel_idx(i: f32, n: usize) -> usize {
    if i.is_finite() {
        (i.floor().max(0.0) as usize).min(n - 1)
    } else {
        0
    }
}

pub(super) fn int_text(v: f32) -> String {
    format!("{}", v.round() as i64)
}

/// Nearest angle (degrees) whose tangent is a ratio of small integers (0..6): a coordinate
/// turned by it still repeats over the tile.
fn tile_angle(deg: f32, ok: impl Fn(f32) -> bool) -> f32 {
    let mut best = (f32::MAX, deg);
    for q in 0..=6i32 {
        for m in 0..=6i32 {
            if q == 0 && m == 0 {
                continue;
            }
            let base = (q as f32).atan2(m as f32).to_degrees();
            for turn in [-360.0f32, -270.0, -180.0, -90.0, 0.0, 90.0, 180.0, 270.0, 360.0] {
                let a = base + turn;
                let e = (a - deg).abs();
                if e < best.0 && ok(a) {
                    best = (e, a);
                }
            }
        }
    }
    best.1
}

#[cfg(test)]
mod angle_tests {
    #[test]
    fn tile_angles_are_rational_and_near() {
        assert_eq!(super::tile_angle(45.0, |_| true), 45.0);
        assert_eq!(super::tile_angle(-90.0, |_| true), -90.0);
        let a = super::tile_angle(30.0, |_| true);
        assert!((a - 30.0).abs() < 2.0, "{a}");
        let t = a.to_radians().tan();
        assert!((1..=6).any(|m| ((t * m as f32) - (t * m as f32).round()).abs() < 1e-3));
    }
}
