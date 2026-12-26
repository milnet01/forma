//! `text()` / `textd()`.
use super::{font, int_text, konst, lin_sc, Cx, Expr, StrV, TextN, TextSrc, Ty, LZ, N, R, Z};

impl Cx {
    /// text(s, at=vec(0.5,0.5), size=0.2, rot=0, align=0, aspect=1, weight=0.12, font=0, p=uv,
    /// fit=vec(w,h), fit_ref="00")
    /// `textd(…)`, same arguments: signed distance to the ink in units of p (vertical units
    /// when `aspect` is not 1), negative inside, for fill/stroke/bevel/glow.
    pub(super) fn text(&mut self, pos: &[Expr], named: &[(String, Expr)], dist: bool) -> R {
        self.argc(if dist { "textd" } else { "text" }, pos, 1, 1)?;
        let mut consts = vec![];
        let (mut p, mut at) = (None, None);
        let (mut fit, mut rot, mut rot_k) = (None, None, 0.0f32);
        let mut fit_ref = None;
        for (n, e) in named {
            match n.as_str() {
                "fit_ref" => {
                    fit_ref = Some(match self.str_val(e)? {
                        Some(StrV::One(s)) => s,
                        Some(StrV::Pick(..)) => {
                            return self.e("text: 'fit_ref' must be a constant string");
                        }
                        None => {
                            let (a, t, _) = self.num(e, "text")?;
                            match (konst(&a), t) {
                                (Some(k), Ty::F) => int_text(k[0]),
                                _ => return self.e("text: 'fit_ref' must be a constant string"),
                            }
                        }
                    });
                }
                "fit" | "rot" => {
                    let (a, t, _) = self.num(e, "text")?;
                    if t == Ty::V3 || (n == "rot" && t != Ty::F) {
                        return self.e(format!(
                            "text: '{n}' must be a {}, got {}",
                            if n == "rot" { "float" } else { "vec2 or float" },
                            t.name()
                        ));
                    }
                    match (n.as_str(), konst(&a)) {
                        ("fit", _) => fit = Some((a, t.w())),
                        (_, Some(k)) => rot_k = k[0],
                        _ => rot = Some(a),
                    }
                }
                "p" | "at" => {
                    let (a, t, l) = self.num(e, "text")?;
                    if t != Ty::V2 {
                        return self.e(format!("text: '{n}' must be a vec2, got {}", t.name()));
                    }
                    if n == "p" {
                        p = Some((a, l))
                    } else {
                        at = Some(a)
                    }
                }
                _ => consts.push((n.clone(), e.clone())),
            }
        }
        let pr = self.params(
            "text",
            &[],
            0,
            &consts,
            &[
                ("size", 0.2),
                ("rot", 0.0),
                ("align", 0.0),
                ("aspect", 1.0),
                ("weight", 0.12),
                ("font", 0.0),
            ],
        )?;
        let (size, weight) = (pr[0].abs().max(1e-5), pr[4].clamp(0.01, 0.6));
        let gap = font::GAP + weight * font::CAP;
        let f = font::font();
        let fixed = |s: &str| {
            let (items, w) = f.layout(s, gap);
            TextSrc::Fixed(items, w)
        };
        let src = match (self.str_val(&pos[0])?, &pos[0]) {
            (Some(StrV::One(s)), _) => fixed(&s),
            (Some(StrV::Pick(slot, opts)), _) => TextSrc::Pick(
                N::Slot(slot),
                opts.iter().map(|s| f.layout(s, gap)).collect(),
            ),
            (None, e) => {
                let (n, t, _) = self.num(e, "text")?;
                if t != Ty::F {
                    return self.e(format!(
                        "text: the 1st argument is a string or a number, got {}",
                        t.name()
                    ));
                }
                match konst(&n) {
                    Some(k) => fixed(&int_text(k[0])),
                    None => TextSrc::Num(n),
                }
            }
        };
        let half = {
            let mut c = Z;
            c[0] = 0.5;
            c[1] = 0.5;
            N::Const(c)
        };
        let (p, lp) = p.unwrap_or((N::Uv, [[1.0, 0.0], [0.0, 1.0], [0.0; 2]]));
        // footprint of a pixel in the space of `p`: known derivative (uv, pos*k), else the
        // scale of `.local`, else assume p = uv
        let mut foot = [lp[0][0].hypot(lp[0][1]), lp[1][0].hypot(lp[1][1])];
        if foot[0] <= 0.0 || foot[1] <= 0.0 {
            foot = lp[2];
        }
        if foot[0] <= 0.0 || foot[1] <= 0.0 {
            foot = [1.0, 1.0];
        }
        // with `fit` and no `size`, only the box sets the size
        let k = if fit.is_some() && !consts.iter().any(|c| c.0 == "size") {
            0.0
        } else {
            font::CAP / size
        };
        let aspect = if pr[3] > 0.0 { pr[3] } else { 1.0 };
        let r = (pr[1] + rot_k).to_radians();
        self.has_text = true;
        Ok((
            N::Text(Box::new(TextN {
                src,
                p,
                at: at.unwrap_or(half),
                k,
                cs: [r.cos(), r.sin()],
                rot,
                fit,
                fit_w: fit_ref.map_or(0.0, |s| f.layout(&s, gap).1),
                aspect,
                hw: 0.5 * weight * font::CAP,
                gap,
                align: pr[2].clamp(-1.0, 1.0),
                slant: if pr[5] >= 0.5 { 0.2 } else { 0.0 },
                px: (foot[0] * aspect).max(foot[1]),
                dist,
            })),
            Ty::F,
            if dist {
                lin_sc([foot[0].max(foot[1]), 0.0])
            } else {
                LZ
            },
        ))
    }
}
