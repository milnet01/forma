//! Expressions: operators, constant folding, coordinates and the builtin calls.
use super::{
    brick, builtins, err, ev, keep_sc, konst, lin_sc, named_color, noise, pure_const, row, sc1,
    sc_row, suggest, tile_fit, v3, BlurPass, Cell, Coord, Ctx, Cx, Error, Expr, Lin, Op, Ty,
    BRICKS, F1, F2, F3, INPUTS, LATE, LZ, MAX_DEPTH, MAX_PASSES, MAX_WORK, MESH, MESH_W, N, NK, R,
    SHAPES, V, Z,
};

impl Cx {
    pub(super) fn e<T>(&self, m: impl Into<String>) -> Result<T, Error> {
        err(self.line, m)
    }

    /// Seed of a call: its own per call site, or, with `seed=k` (k ≠ 0), the same for every
    /// call that passes k, so `voronoi(p, seed=1)` and `voronoi(q, seed=1)` share their cells.
    pub(super) fn next_seed(&mut self, user: u32) -> u32 {
        self.site += 1;
        if user != 0 {
            return noise::hash_u32(self.seed ^ user.wrapping_mul(0xc2b2_ae35) ^ 0x5EED);
        }
        noise::hash_u32(self.seed ^ self.site.wrapping_mul(0x85eb_ca6b))
    }

    pub(super) fn num(&mut self, e: &Expr, what: &str) -> R {
        let r = self.expr(e)?;
        if !r.1.num() {
            return self.e(format!(
                "{what}: expected a number or vector, got {}",
                r.1.name()
            ));
        }
        Ok(r)
    }

    pub(super) fn fold(&self, n: N, ty: Ty, lin: Lin) -> R {
        // Constant folding: a tree that depends on neither the pixel nor a slot is evaluated now.
        if pure_const(&n) && !matches!(n, N::Const(_)) {
            let c = Ctx {
                uv: [0.0; 2],
                px: [0; 2],
                slots: &[],
                blurs: &[],
                res: 1,
                tile: [false; 2],
                mesh: &[0.0; MESH_W],
                ink: &Cell::new(f32::INFINITY),
                taint: &[],
                lazy: None,
            };
            let v = ev(&n, &c);
            return Ok((N::Const(v), ty, LZ));
        }
        Ok((n, ty, lin))
    }

    pub(super) fn expr(&mut self, e: &Expr) -> R {
        self.work += 1;
        if self.work > MAX_WORK {
            return self.e(format!(
                "program too large after def expansion (more than {MAX_WORK} expressions)"
            ));
        }
        if self.depth >= MAX_DEPTH {
            return self.e(format!(
                "expression too deeply nested after def expansion (more than {MAX_DEPTH} levels)"
            ));
        }
        self.depth += 1;
        let r = self.expr_in(e);
        self.depth -= 1;
        r
    }

    pub(super) fn expr_in(&mut self, e: &Expr) -> R {
        match e {
            Expr::Num(v) => {
                let mut c = Z;
                c[0] = *v;
                Ok((N::Const(c), Ty::F, LZ))
            }
            Expr::Col(c) => Ok((N::Const(v3([c[0], c[1], c[2]])), Ty::V3, LZ)),
            Expr::Str(_) => self.e("a string is only valid as the 1st argument of text()"),
            Expr::Range(..) => {
                self.e("a..b is only valid in sum/prod/min/max(i, a..b, expression)")
            }
            Expr::Var(n) => match n.as_str() {
                "uv" => Ok((N::Uv, Ty::V2, [[1.0, 0.0], [0.0, 1.0], [0.0; 2]])),
                "pos" => Ok((
                    N::Pos(self.scale),
                    Ty::V2,
                    [[self.scale, 0.0], [0.0, self.scale], [0.0; 2]],
                )),
                _ => match self.vars.get(n).cloned() {
                    Some(v) => {
                        self.read.insert(v.slot);
                        match v.k {
                            Some(k) => Ok((N::Const(k), v.ty, LZ)),
                            None => Ok((N::Slot(v.slot), v.ty, v.lin)),
                        }
                    }
                    None if self.records.contains_key(n) => {
                        let list: Vec<&str> =
                            self.records[n].iter().map(|x| x.0.as_str()).collect();
                        self.e(format!(
                            "'{n}' is a record: read a field (fields: {})",
                            list.join(", ")
                        ))
                    }
                    None if self.strs.contains_key(n) => self.e(format!(
                        "'{n}' is a string: it is only valid in text({n}, ...)"
                    )),
                    None if MESH.iter().any(|m| m.0 == n) => {
                        let &(_, off, w) = MESH.iter().find(|m| m.0 == n).unwrap();
                        if self.tile {
                            return self.e(format!(
                                "'{n}' is a mesh input: a `tile` texture cannot read it"
                            ));
                        }
                        if !self.blurs.is_empty() {
                            return self.e(format!(
                                "'{n}' is a mesh input: it cannot be combined with blur() or grad()"
                            ));
                        }
                        self.mesh = true;
                        let ty = if w == 3 { Ty::V3 } else { Ty::F };
                        Ok((N::Mesh(off, w), ty, LZ))
                    }
                    None if n == "color" => {
                        self.used[2] = true;
                        let c = self.color;
                        Ok((N::Const(v3([c[0], c[1], c[2]])), Ty::V3, LZ))
                    }
                    None if INPUTS.contains(&n.as_str()) => {
                        let i = (n == "aspect") as usize;
                        self.used[i] = true;
                        let mut c = Z;
                        c[0] = self.env[i];
                        Ok((N::Const(c), Ty::F, LZ))
                    }
                    None if named_color(n).is_some() => {
                        let c = named_color(n).unwrap();
                        Ok((N::Const(v3([c[0], c[1], c[2]])), Ty::V3, LZ))
                    }
                    None => {
                        let mut names: Vec<&str> = self.vars.keys().map(|s| s.as_str()).collect();
                        names.extend(["uv", "pos"]);
                        let hint = if builtins().any(|b| b == n) {
                            format!(" ({n} is a function: write {n}(...))")
                        } else {
                            suggest(n, names.into_iter())
                        };
                        self.e(format!("unknown variable '{n}'{hint}"))
                    }
                },
            },
            Expr::Neg(a) => {
                let (a, t, l) = self.num(a, "'-'")?;
                let w = t.w();
                let mut nl = LZ;
                for i in 0..3 {
                    nl[i] = [-l[i][0], -l[i][1]];
                }
                if w <= 2 {
                    // row 2 holds a scale (see `sc1`), not a derivative
                    nl[2] = [l[2][0].abs(), l[2][1].abs()];
                }
                self.fold(N::Un(F1::Neg, Box::new(a), w), t, nl)
            }
            Expr::Bin(op, a, b) => {
                let f = match op {
                    Op::Add => F2::Add,
                    Op::Sub => F2::Sub,
                    Op::Mul => F2::Mul,
                    Op::Div => F2::Div,
                    Op::Pow => F2::Pow,
                    Op::Lt => F2::Lt,
                    Op::Gt => F2::Gt,
                    Op::Le => F2::Le,
                    Op::Ge => F2::Ge,
                };
                let ra = self.num(a, "operator")?;
                let rb = self.num(b, "operator")?;
                self.bin(f, ra, rb)
            }
            Expr::Rec(_) => {
                self.e("a record {...} is not a value: read one of its fields (`{a=1}.a`)")
            }
            Expr::Field(a, f) if self.is_rec(a) => self.rec_field(a, f),
            Expr::Field(a, f) => {
                let (n, t, l) = self.expr(a)?;
                let fields = match t {
                    Ty::Rec(b, _) => Some(BRICKS[b as usize].fields),
                    _ => None,
                };
                // fields known from the constant parameters (e.g. `grid(...).cell`)
                if let (Ty::Rec(b, pi), Some(fold)) = (t, t.rec().and_then(|b| b.fold)) {
                    let w = BRICKS[b as usize]
                        .fields
                        .iter()
                        .find(|x| x.0 == f)
                        .map(|x| x.2);
                    if let (Some(w), Some(v)) = (w, fold(f, &self.recs[pi as usize])) {
                        let mut c = Z;
                        c[..3].copy_from_slice(&v);
                        return Ok((N::Const(c), Ty::from_w(w), LZ));
                    }
                }
                if let Some(fs) = fields {
                    let Some(&(_, off, w)) = fs.iter().find(|x| x.0 == f) else {
                        let list: Vec<&str> = fs.iter().map(|x| x.0).collect();
                        return self.e(format!(
                            "unknown field '{f}' for {} (fields: {})",
                            t.name(),
                            list.join(", ")
                        ));
                    };
                    let idx = [off, off + 1, off + 2];
                    let nt = Ty::from_w(w);
                    // `.local`: the 3rd row keeps the scale (d local / d uv) for the anti-aliasing of text()
                    let lin = match (t, f.as_str()) {
                        (Ty::Rec(..), "local") => [[0.0; 2], [0.0; 2], l[2]],
                        // a cell centre (or a hair's root) in units of p moves with p: a pattern
                        // of it repeats with the tile (`noise(v.cell*0.5)`)
                        (Ty::Rec(b, _), "cell" | "center" | "root")
                            if BRICKS[b as usize].periodic
                                && BRICKS[b as usize].name != "cells" =>
                        {
                            [l[0], l[1], [0.0; 2]]
                        }
                        // distance in units of p: its scale, for fill()/stroke()
                        (Ty::Rec(b, _), f) if BRICKS[b as usize].dist.contains(&f) => {
                            lin_sc([l[0][0].hypot(l[0][1]).max(l[1][0].hypot(l[1][1])), 0.0])
                        }
                        _ => LZ,
                    };
                    return self.fold(N::Swz(Box::new(n), idx, w), nt, lin);
                }
                let w = t.w();
                if f.len() > 3 {
                    return self.e(format!("swizzle '.{f}' too long (3 components max)"));
                }
                let mut idx = [0u8; 3];
                let mut nl = LZ;
                for (i, ch) in f.chars().enumerate() {
                    let k = match ch {
                        'x' | 'r' => 0,
                        'y' | 'g' => 1,
                        'z' | 'b' => 2,
                        _ => {
                            return self.e(format!("invalid component '.{ch}' (x y z or r g b)"));
                        }
                    };
                    if k >= w {
                        return self.e(format!("'.{f}': a {} has no component '{ch}'", t.name()));
                    }
                    idx[i] = k;
                    nl[i] = row(&l, w, k as usize);
                }
                let nw = f.len() as u8;
                if nw <= 2 && w <= 2 {
                    let sc = sc_row(&l, w);
                    nl[2] = [
                        sc[idx[0] as usize],
                        if nw == 2 { sc[idx[1] as usize] } else { 0.0 },
                    ];
                }
                self.fold(N::Swz(Box::new(n), idx, nw), Ty::from_w(nw), nl)
            }
            Expr::Call(name, pos, named) => self.call(name, pos, named),
        }
    }

    pub(super) fn bin(&mut self, f: F2, (a, ta, la): (N, Ty, Lin), (b, tb, lb): (N, Ty, Lin)) -> R {
        let (wa, wb) = (ta.w(), tb.w());
        if wa != wb && wa != 1 && wb != 1 {
            return self.e(format!(
                "incompatible types: {} and {}",
                ta.name(),
                tb.name()
            ));
        }
        let w = wa.max(wb);
        let mut nl = LZ;
        let (ka, kb) = (konst(&a), konst(&b));
        // x * 0 = 0: a branch masked out by a constant (e.g. `text(…)*step(0.5, face)` on a
        // side face) disappears from the tree, so cells that differ only there render alike
        let zero =
            |k: &Option<V>, wk: u8| k.is_some_and(|k| k[..wk as usize].iter().all(|&x| x == 0.0));
        if f == F2::Mul && (zero(&ka, wa) || zero(&kb, wb)) {
            return Ok((N::Const(Z), Ty::from_w(w), LZ));
        }
        for i in 0..w as usize {
            let (ra, rb) = (row(&la, wa, i), row(&lb, wb, i));
            let ca = |k: &V| k[if wa == 1 { 0 } else { i }];
            let cb = |k: &V| k[if wb == 1 { 0 } else { i }];
            nl[i] = match f {
                F2::Add => [ra[0] + rb[0], ra[1] + rb[1]],
                F2::Sub => [ra[0] - rb[0], ra[1] - rb[1]],
                F2::Mul => match (&ka, &kb) {
                    (_, Some(k)) => [ra[0] * cb(k), ra[1] * cb(k)],
                    (Some(k), _) => [rb[0] * ca(k), rb[1] * ca(k)],
                    _ => [0.0; 2],
                },
                F2::Div => match &kb {
                    Some(k) if cb(k) != 0.0 => [ra[0] / cb(k), ra[1] / cb(k)],
                    _ => [0.0; 2],
                },
                _ => [0.0; 2],
            };
        }
        if w == 1 {
            // scale of a distance (see `sc1`): follows + - min max, and * / by a constant
            let (sa, sb) = (sc1(&la), sc1(&lb));
            let k = |c: &Option<V>| c.map(|k| k[0].abs());
            nl[2][0] = match f {
                F2::Add | F2::Sub | F2::Min | F2::Max => sa.max(sb),
                F2::Mul => match (k(&ka), k(&kb)) {
                    (_, Some(y)) => sa * y,
                    (Some(x), _) => sb * x,
                    _ => 0.0,
                },
                F2::Div => match k(&kb) {
                    Some(y) if y > 0.0 => sa / y,
                    _ => 0.0,
                },
                // repeated coordinate (cells): same scale
                F2::Mod if kb.is_some() => sa,
                _ => 0.0,
            };
        }
        if w == 2 {
            // indicative scale (see `.local`): follows + - and * / by a constant
            let (ha, hb) = (
                if wa == 2 { la[2] } else { [0.0; 2] },
                if wb == 2 { lb[2] } else { [0.0; 2] },
            );
            let k =
                |c: &Option<V>, wc: u8, i: usize| c.map(|k| k[if wc == 1 { 0 } else { i }].abs());
            nl[2] = match f {
                F2::Add | F2::Sub | F2::Min | F2::Max => [ha[0].max(hb[0]), ha[1].max(hb[1])],
                F2::Mul => match (k(&kb, wb, 0), k(&kb, wb, 1), k(&ka, wa, 0), k(&ka, wa, 1)) {
                    (Some(x), Some(y), ..) => [ha[0] * x, ha[1] * y],
                    (_, _, Some(x), Some(y)) => [hb[0] * x, hb[1] * y],
                    _ => [0.0; 2],
                },
                F2::Div => match (k(&kb, wb, 0), k(&kb, wb, 1)) {
                    (Some(x), Some(y)) if x > 0.0 && y > 0.0 => [ha[0] / x, ha[1] / y],
                    _ => [0.0; 2],
                },
                _ => [0.0; 2],
            };
        }
        self.fold(
            N::Bi(f, Box::new(a), Box::new(b), wa, wb, w),
            Ty::from_w(w),
            nl,
        )
    }

    /// Coordinate of a lattice function. With `tile`, each component is rescaled so that one
    /// image period holds a whole number (at least `fit`; None: as is) of lattice periods, whichever uv
    /// axis it follows (swapped, mirrored or mixed in a rational ratio such as 45°).
    pub(super) fn coord(
        &mut self,
        p: N,
        t: Ty,
        l: &Lin,
        fname: &str,
        fit: Option<i32>,
    ) -> Result<Coord, Error> {
        if !matches!(t, Ty::F | Ty::V2) {
            return self.e(format!(
                "{fname} expects a float or vec2 coordinate, got {}",
                t.name()
            ));
        }
        let mut sc = [1.0; 2];
        let mut per = [0; 2];
        if let (true, Some(min_per)) = (self.tile, fit) {
            for i in 0..t.w() as usize {
                // only the axes that repeat constrain the frequency
                let row = [
                    if self.wrap[0] { l[i][0] } else { 0.0 },
                    if self.wrap[1] { l[i][1] } else { 0.0 },
                ];
                match tile_fit(row, min_per) {
                    Ok(Some((s, n))) => {
                        // rounding to whole periods moves the frequency a little; a turned
                        // coordinate may only repeat at a far higher (or lower) one
                        if !(0.75..=1.34).contains(&s) {
                            let why = if super::axis_scale(row).is_some() {
                                "whole periods across the image"
                            } else {
                                "a turned coordinate repeats at 0°, 45°, 90° or atan(a/b) for small a, b: 26.57°, 18.43°…"
                            };
                            let msg = format!(
                                "line {}: {fname}: with `tile`, the coordinate's frequency becomes {s:.2}× to repeat ({why})",
                                self.line
                            );
                            if !self.warn.contains(&msg) {
                                self.warn.push(msg);
                            }
                        }
                        (sc[i], per[i]) = (s, n)
                    }
                    Ok(None) => {}
                    Err(r) => {
                        return self.e(format!(
                            "{fname}: with `tile`, a coordinate mixing uv.x and uv.y in ratio {r:.3} cannot repeat seamlessly (turn by multiples of 90° or 45°, or use integer ratios)"
                        ))
                    }
                }
            }
        }
        Ok(Coord {
            p,
            pw: t.w(),
            sc,
            per,
            d: [l[0], l[1]],
        })
    }

    /// Constant named parameters. `spec` = (name, default). Positional arguments after the
    /// first `skip` fill the parameters in order.
    pub(super) fn params(
        &mut self,
        fname: &str,
        pos: &[Expr],
        skip: usize,
        named: &[(String, Expr)],
        spec: &[(&str, f32)],
    ) -> Result<Vec<f32>, Error> {
        let mut out: Vec<f32> = spec.iter().map(|s| s.1).collect();
        if pos.len() > skip + spec.len() {
            return self.e(format!(
                "{fname}: too many arguments ({} max)",
                skip + spec.len()
            ));
        }
        let mut set = |cx: &mut Cx, i: usize, e: &Expr| -> Result<(), Error> {
            let (n, t, _) = cx.expr(e)?;
            match (konst(&n), t) {
                (Some(k), Ty::F) if k[0].is_finite() => {
                    out[i] = k[0];
                    Ok(())
                }
                (Some(_), Ty::F) => cx.e(format!("{fname}: '{}' is not finite", spec[i].0)),
                _ => cx.e(format!(
                    "{fname}: '{}' must be a constant (number, rand(), pick())",
                    spec[i].0
                )),
            }
        };
        for (i, e) in pos.iter().enumerate().skip(skip) {
            set(self, i - skip, e)?;
        }
        for (n, e) in named {
            let Some(i) = spec.iter().position(|s| s.0 == n) else {
                let list: Vec<&str> = spec.iter().map(|s| s.0).collect();
                return self.e(format!(
                    "{fname}: unknown argument '{n}' (valid: {})",
                    list.join(", ")
                ));
            };
            set(self, i, e)?;
        }
        Ok(out)
    }

    pub(super) fn argc(
        &self,
        fname: &str,
        pos: &[Expr],
        lo: usize,
        hi: usize,
    ) -> Result<(), Error> {
        if pos.len() < lo || pos.len() > hi {
            let n = if lo == hi {
                format!("{lo}")
            } else {
                format!("{lo} to {hi}")
            };
            return self.e(format!(
                "{fname} expects {n} argument(s), got {}",
                pos.len()
            ));
        }
        Ok(())
    }

    pub(super) fn call(&mut self, name: &str, pos: &[Expr], named: &[(String, Expr)]) -> R {
        let simple = |cx: &Cx| -> Result<(), Error> {
            if let Some((n, _)) = named.first() {
                return cx.e(format!("{name} has no named argument '{n}'"));
            }
            Ok(())
        };
        if LATE.contains(&name) {
            if let Some(d) = self.defs.get(name).cloned() {
                return self.call_def(&d, pos, named);
            }
        }
        if SHAPES.contains(&name) {
            if let Some(d) = self.defs.get(name).cloned() {
                return self.call_def(&d, pos, named);
            }
            return self.shape(name, pos, named);
        }
        if let Some(b) = brick::find(name) {
            if !BRICKS[b as usize].reserved {
                if let Some(d) = self.defs.get(name).cloned() {
                    return self.call_def(&d, pos, named);
                }
            }
            return self.brick(b, pos, named);
        }
        match name {
            "rgb" | "vec" => {
                simple(self)?;
                if name == "rgb" && pos.len() == 1 {
                    let (a, t, l) = self.num(&pos[0], "rgb")?;
                    if t != Ty::F {
                        return self.e("rgb(x) expects a float (grey); use a vec3 directly");
                    }
                    return self.fold(
                        N::Swz(Box::new(a), [0, 0, 0], 3),
                        Ty::V3,
                        [l[0], l[0], l[0]],
                    );
                }
                let mut parts = vec![];
                let mut nl = LZ;
                let mut w = 0u8;
                let mut sc = vec![];
                for e in pos {
                    let (a, t, l) = self.num(e, name)?;
                    for i in 0..t.w() as usize {
                        if (w as usize + i) < 3 {
                            nl[w as usize + i] = l[i];
                        }
                    }
                    if t.w() <= 2 {
                        sc.extend_from_slice(&sc_row(&l, t.w())[..t.w() as usize]);
                    }
                    w += t.w();
                    parts.push((a, t.w()));
                }
                if w == 2 && sc.len() == 2 {
                    // indicative scale per component (see `.local`)
                    nl[2] = [sc[0], sc[1]];
                }
                let ok = if name == "rgb" {
                    w == 3
                } else {
                    w == 2 || w == 3
                };
                if !ok {
                    return self.e(format!(
                        "{name}(...): {} components in total, expected {}",
                        w,
                        if name == "rgb" {
                            "3 (or 1 for a grey)"
                        } else {
                            "2 or 3"
                        }
                    ));
                }
                self.fold(N::Gather(parts), Ty::from_w(w), nl)
            }
            "fract" | "floor" | "round" | "abs" | "sin" | "cos" | "sqrt" | "exp" => {
                simple(self)?;
                self.argc(name, pos, 1, 1)?;
                let (a, t, l) = self.num(&pos[0], name)?;
                let f = match name {
                    "fract" => F1::Fract,
                    "floor" => F1::Floor,
                    "round" => F1::Round,
                    "abs" => F1::Abs,
                    "sin" => F1::Sin,
                    "cos" => F1::Cos,
                    "exp" => F1::Exp,
                    _ => F1::Sqrt,
                };
                let nl = match name {
                    "floor" | "round" => l,
                    // a folded or repeated coordinate (distance) keeps its scale
                    "abs" | "fract" if t.w() <= 2 => lin_sc(sc_row(&l, t.w())),
                    _ => LZ,
                };
                self.fold(N::Un(f, Box::new(a), t.w()), t, nl)
            }
            "sum" | "prod" | "min" | "max"
                if pos.len() == 3 && matches!(pos[1], Expr::Range(..)) =>
            {
                simple(self)?;
                self.reduce(name, pos)
            }
            "sum" | "prod" => self.e(format!(
                "{name}(i, a..b, expression): expects an index, a range and an expression"
            )),
            "min" | "max" if pos.len() > 2 => {
                simple(self)?;
                let f = if name == "min" { F2::Min } else { F2::Max };
                let mut acc = self.num(&pos[0], name)?;
                for e in &pos[1..] {
                    let b = self.num(e, name)?;
                    acc = self.bin(f, acc, b)?;
                    acc.2 = keep_sc(acc.2, acc.1);
                }
                Ok(acc)
            }
            "min" | "max" | "pow" | "step" | "posterize" | "mod" | "atan2" => {
                simple(self)?;
                self.argc(name, pos, 2, 2)?;
                let a = self.num(&pos[0], name)?;
                let b = self.num(&pos[1], name)?;
                let f = match name {
                    "min" => F2::Min,
                    "max" => F2::Max,
                    "pow" => F2::Pow,
                    "posterize" => F2::Poster,
                    "mod" => F2::Mod,
                    "atan2" => F2::Atan2,
                    _ => F2::Step,
                };
                let mut r = self.bin(f, a, b)?;
                r.2 = if matches!(f, F2::Min | F2::Max | F2::Mod) {
                    keep_sc(r.2, r.1)
                } else {
                    LZ
                };
                Ok(r)
            }
            "mix" | "clamp" | "smoothstep" => {
                let f = match name {
                    "mix" => F3::Mix,
                    "clamp" => F3::Clamp,
                    _ => F3::Smooth,
                };
                let mut args: Vec<(N, Ty, Lin)> = vec![];
                if name == "clamp" {
                    self.argc(name, pos, 1, 3)?;
                    for e in pos {
                        args.push(self.num(e, name)?);
                    }
                    let one = |v: f32| {
                        let mut c = Z;
                        c[0] = v;
                        (N::Const(c), Ty::F, LZ)
                    };
                    if args.len() < 2 {
                        args.push(one(0.0));
                    }
                    if args.len() < 3 {
                        args.push(one(1.0));
                    }
                    for (n, e) in named {
                        let i = match n.as_str() {
                            "lo" => 1,
                            "hi" => 2,
                            _ => return self.e(format!("clamp: unknown argument '{n}' (lo, hi)")),
                        };
                        args[i] = self.num(e, name)?;
                    }
                } else {
                    simple(self)?;
                    self.argc(name, pos, 3, 3)?;
                    for e in pos {
                        args.push(self.num(e, name)?);
                    }
                }
                let ws = [args[0].1.w(), args[1].1.w(), args[2].1.w()];
                let w = *ws.iter().max().unwrap();
                if ws.iter().any(|&x| x != 1 && x != w) {
                    let names: Vec<&str> = args.iter().map(|a| a.1.name()).collect();
                    return self.e(format!("{name}: incompatible types ({})", names.join(", ")));
                }
                let mut nl = LZ;
                if let (F3::Mix, Some(t)) = (f, konst(&args[2].0)) {
                    for i in 0..w as usize {
                        let tt = t[if ws[2] == 1 { 0 } else { i }];
                        let (a, b) = (row(&args[0].2, ws[0], i), row(&args[1].2, ws[1], i));
                        nl[i] = [a[0] * (1.0 - tt) + b[0] * tt, a[1] * (1.0 - tt) + b[1] * tt];
                    }
                }
                if w == 1 {
                    // scale of a distance: mix of two, clamp of one
                    nl[2][0] = match f {
                        F3::Mix => sc1(&args[0].2).max(sc1(&args[1].2)),
                        F3::Clamp => sc1(&args[0].2),
                        F3::Smooth => 0.0,
                    };
                }
                let mut it = args.into_iter().map(|a| a.0);
                let arr = [it.next().unwrap(), it.next().unwrap(), it.next().unwrap()];
                self.fold(N::Tri(f, Box::new(arr), ws, w), Ty::from_w(w), nl)
            }
            "length" | "lum" => {
                simple(self)?;
                self.argc(name, pos, 1, 1)?;
                let (a, t, l) = self.num(&pos[0], name)?;
                if name == "lum" {
                    if t != Ty::V3 {
                        return self.e("lum expects an rgb colour");
                    }
                    return self.fold(N::Lum(Box::new(a)), Ty::F, LZ);
                }
                // `length(p - c) - r`: a distance with the scale of p, for fill()/stroke()
                let sc = sc_row(&l, t.w());
                let nl = lin_sc([sc[0].max(sc[1]), 0.0]);
                self.fold(N::Length(Box::new(a), t.w()), Ty::F, nl)
            }
            "dot" => {
                simple(self)?;
                self.argc(name, pos, 2, 2)?;
                let (a, ta, _) = self.num(&pos[0], name)?;
                let (b, tb, _) = self.num(&pos[1], name)?;
                if ta != tb {
                    return self.e(format!(
                        "dot: different types ({}, {})",
                        ta.name(),
                        tb.name()
                    ));
                }
                self.fold(N::Dot(Box::new(a), Box::new(b), ta.w()), Ty::F, LZ)
            }
            "hash" => {
                self.argc(name, pos, 1, 1)?;
                let pr = self.params(name, pos, 1, named, &[("seed", 0.0)])?;
                let (a, t, _) = self.num(&pos[0], name)?;
                // a function of its value: every `hash(x)` of a variant agrees (not per call)
                let s =
                    noise::hash_u32(self.seed ^ (pr[0] as u32).wrapping_mul(0xc2b2_ae35) ^ 0x4a53);
                self.fold(N::Hash(Box::new(a), t.w(), s), Ty::F, LZ)
            }
            "noise" | "perlin" | "fbm" | "ridged" => {
                self.argc(name, pos, 1, 4)?;
                let kind = match name {
                    "noise" => NK::Value,
                    "perlin" => NK::Perlin,
                    "fbm" => NK::Fbm,
                    _ => NK::Ridged,
                };
                let pr = if matches!(kind, NK::Fbm | NK::Ridged) {
                    self.params(
                        name,
                        pos,
                        1,
                        named,
                        &[("oct", 5.0), ("gain", 0.5), ("lac", 2.0), ("seed", 0.0)],
                    )?
                } else {
                    let p = self.params(name, pos, 1, named, &[("seed", 0.0)])?;
                    vec![1.0, 0.5, 2.0, p[0]]
                };
                let (p, t, l) = self.expr(&pos[0])?;
                // a vec3 coordinate: solid 3D noise (mesh positions), which does not repeat
                let c = if t == Ty::V3 {
                    if self.tile {
                        return self.e(format!("{name}: a vec3 coordinate (3D noise) does not repeat: drop `tile` or pass a vec2"));
                    }
                    Coord {
                        p,
                        pw: 3,
                        sc: [1.0; 2],
                        per: [0; 2],
                        d: [[0.0; 2]; 2],
                    }
                } else {
                    // a value-noise lattice needs 2 cells per period (1 cell = one flat value)
                    self.coord(p, t, &l, name, Some(2))?
                };
                let s = self.next_seed(pr[3] as u32);
                Ok((
                    N::Noise(
                        Box::new(c),
                        kind,
                        (pr[0] as u32).clamp(1, 10),
                        pr[1],
                        pr[2],
                        s,
                    ),
                    Ty::F,
                    LZ,
                ))
            }
            "warp" => {
                self.argc(name, pos, 1, 5)?;
                let pr = self.params(
                    name,
                    pos,
                    1,
                    named,
                    &[("amount", 0.3), ("oct", 3.0), ("freq", 1.0), ("seed", 0.0)],
                )?;
                let (p, t, l) = self.expr(&pos[0])?;
                if t != Ty::V2 {
                    return self.e(format!("warp expects a vec2 coordinate, got {}", t.name()));
                }
                // warp returns p moved by a noise: fitting only sets the noise's frequency
                let c = self.coord(p, t, &l, name, Some(1))?;
                let s = self.next_seed(pr[3] as u32);
                // integer freq to stay periodic; a noise lattice needs 2 cells per period
                let mut fq = if self.tile {
                    pr[2].round().max(1.0)
                } else {
                    pr[2]
                };
                if self.tile && c.per.iter().any(|&n| n > 0 && (n as f32 * fq) < 2.0) {
                    fq *= 2.0;
                }
                Ok((
                    N::Warp(Box::new(c), pr[0], (pr[1] as u32).clamp(1, 8), fq, s),
                    Ty::V2,
                    l,
                ))
            }
            "stripes" => {
                self.argc(name, pos, 1, 3)?;
                let pr = self.params(name, pos, 1, named, &[("width", 0.5), ("soft", 0.05)])?;
                let (a, t, _) = self.num(&pos[0], name)?;
                if t != Ty::F {
                    return self.e("stripes expects a float (e.g. stripes(pos.x*8))");
                }
                self.fold(N::Stripes(Box::new(a), pr[0], pr[1]), Ty::F, LZ)
            }
            "gauss" => {
                self.argc(name, pos, 0, 0)?;
                let pr = self.params(name, pos, 0, named, &[("seed", 0.0)])?;
                let s = self.next_seed(pr[0] as u32);
                Ok((N::Gauss(s), Ty::F, LZ))
            }
            "blur" => {
                self.argc(name, pos, 1, 2)?;
                let pr = self.params(name, pos, 1, named, &[("r", 0.01)])?;
                let (a, t, _) = self.num(&pos[0], name)?;
                let w = t.w();
                if self.mesh {
                    return self.e("blur() cannot be combined with the mesh inputs (wpos, n, ...)");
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
                    w,
                    // fraction of the texture: beyond 1 nothing changes, only the cost grows
                    radius: if pr[0].is_nan() {
                        0.0
                    } else {
                        pr[0].clamp(0.0, 1.0)
                    },
                    grad: false,
                    dist: false,
                    shadow: None,
                });
                Ok((N::Blur(k, w), t, LZ))
            }
            "sel" => {
                simple(self)?;
                if pos.len() < 2 {
                    return self.e("sel(i, a0, a1, ...) expects an index and at least one choice");
                }
                let (i, ti, _) = self.num(&pos[0], name)?;
                if ti != Ty::F {
                    return self.e(format!("sel: the index must be a float, got {}", ti.name()));
                }
                let mut opts = vec![];
                let mut w = 1u8;
                let mut sc = [0.0f32; 2];
                for e in &pos[1..] {
                    let (a, t, l) = self.num(e, name)?;
                    if t.w() != 1 && w != 1 && t.w() != w {
                        return self.e("sel: choices must have the same type (or be floats)");
                    }
                    w = w.max(t.w());
                    let s = sc_row(&l, t.w());
                    let s = if t.w() == 1 { [s[0], s[0]] } else { s };
                    sc = [sc[0].max(s[0]), sc[1].max(s[1])];
                    opts.push((a, t.w()));
                }
                // a shape picked per cell keeps the scale of the choices
                let nl = match w {
                    1 => lin_sc([sc[0], 0.0]),
                    2 => lin_sc(sc),
                    _ => LZ,
                };
                self.fold(N::Sel(Box::new(i), opts, w), Ty::from_w(w), nl)
            }
            "dist" => {
                simple(self)?;
                self.argc(name, pos, 1, 1)?;
                let (a, t, _) = self.num(&pos[0], name)?;
                if t != Ty::F {
                    return self.e(format!("dist expects a float mask, got {}", t.name()));
                }
                if self.mesh {
                    return self.e("dist() cannot be combined with the mesh inputs (wpos, n, ...)");
                }
                if self.blurs.len() >= MAX_PASSES {
                    return self.e(format!(
                        "too many blur/grad/dist passes ({MAX_PASSES} max per texture)"
                    ));
                }
                let k = self.blurs.len() as u16;
                self.blurs.push(BlurPass {
                    stmt: self.out.len(),
                    node: a,
                    w: 1,
                    radius: 0.0,
                    grad: false,
                    dist: true,
                    shadow: None,
                });
                // a distance in uv units: fill()/stroke() anti-alias it like a shape
                Ok((N::Blur(k, 1), Ty::F, lin_sc([1.0, 0.0])))
            }
            "shadow" => {
                // shadow(h, dir=vec(1,1), len=0.1, soft=0.02): cast shadow of a height
                self.argc(name, pos, 1, 4)?;
                let arg = |k: usize, key: &str| {
                    named
                        .iter()
                        .find(|x| x.0 == key)
                        .map(|x| &x.1)
                        .or(pos.get(k))
                };
                if let Some((n, _)) = named
                    .iter()
                    .find(|x| !matches!(x.0.as_str(), "dir" | "len" | "soft"))
                {
                    return self.e(format!(
                        "shadow has no named argument '{n}' (dir, len, soft)"
                    ));
                }
                let (a, t, _) = self.num(&pos[0], name)?;
                if t != Ty::F {
                    return self.e(format!("shadow expects a float height, got {}", t.name()));
                }
                let dir = match arg(1, "dir") {
                    None => [1.0, 1.0],
                    Some(e) => {
                        let (n, t, _) = self.num(e, name)?;
                        match (konst(&n), t) {
                            (Some(k), Ty::V2) if k[0].is_finite() && k[1].is_finite() => {
                                [k[0], k[1]]
                            }
                            _ => {
                                return self.e(
                                    "shadow: 'dir' must be a constant vec2 (where shadows fall, e.g. vec(1,1))",
                                )
                            }
                        }
                    }
                };
                let norm = dir[0].hypot(dir[1]);
                if norm < 1e-6 {
                    return self.e("shadow: 'dir' must not be zero");
                }
                let len = self.konst_arg(name, "len", arg(2, "len"), 0.1)?;
                let soft = self.konst_arg(name, "soft", arg(3, "soft"), 0.02)?;
                if self.mesh {
                    return self
                        .e("shadow() cannot be combined with the mesh inputs (wpos, n, ...)");
                }
                if self.blurs.len() >= MAX_PASSES {
                    return self.e(format!(
                        "too many blur/grad/dist/shadow passes ({MAX_PASSES} max per texture)"
                    ));
                }
                let k = self.blurs.len() as u16;
                self.blurs.push(BlurPass {
                    stmt: self.out.len(),
                    node: a,
                    w: 1,
                    radius: 0.0,
                    grad: false,
                    dist: false,
                    shadow: Some([
                        dir[0] / norm,
                        dir[1] / norm,
                        len.clamp(1e-4, 1.0),
                        soft.max(1e-4),
                    ]),
                });
                Ok((N::Blur(k, 1), Ty::F, LZ))
            }
            "dither" => {
                self.argc(name, pos, 1, 3)?;
                let pr = self.params(name, pos, 1, named, &[("levels", 2.0), ("cell", 1.0)])?;
                let l = pr[0].round().clamp(2.0, 256.0) - 1.0;
                let cell = pr[1].round().clamp(1.0, 64.0) as u32;
                // floor(clamp(t)*(levels - 1) + threshold) / (levels - 1); t is read once
                let ct = Expr::Call("clamp".into(), vec![pos[0].clone()], vec![]);
                let c = self.num(&ct, name)?;
                let k = |v: f32| {
                    let mut c = Z;
                    c[0] = v;
                    (N::Const(c), Ty::F, LZ)
                };
                let s = self.bin(F2::Mul, c, k(l))?;
                let s = self.bin(F2::Add, s, (N::Bayer(cell), Ty::F, LZ))?;
                let w = s.1.w();
                let f = self.fold(N::Un(F1::Floor, Box::new(s.0), w), s.1, LZ)?;
                self.bin(F2::Div, f, k(l))
            }
            "outline" => {
                self.argc(name, pos, 1, 2)?;
                let w = match (pos.get(1), named) {
                    (Some(w), []) => w.clone(),
                    (None, [(n, w)]) if n == "w" => w.clone(),
                    (None, []) => Expr::Num(0.004),
                    _ => return self.e("outline(mask, w=0.004) expects a mask and a width"),
                };
                let d = Expr::Call("dist".into(), vec![pos[0].clone()], vec![]);
                self.expr(&Expr::Call("stroke".into(), vec![d, w], vec![]))
            }
            "ramp" => {
                simple(self)?;
                if pos.len() < 3 {
                    return self
                        .e("ramp(t, c0, c1, ...) expects a position and at least two stops");
                }
                self.call_def(&ramp_def(pos.len() - 1, self.line), pos, &[])
            }
            "text" => self.text(pos, named, false),
            "rand" => {
                self.argc(name, pos, 0, 2)?;
                let pr = self.params(name, pos, 0, named, &[("a", 0.0), ("b", 1.0)])?;
                let s = self.next_seed(0);
                let mut c = Z;
                c[0] = pr[0] + (pr[1] - pr[0]) * noise::u01(s);
                Ok((N::Const(c), Ty::F, LZ))
            }
            "pick" => {
                simple(self)?;
                if pos.is_empty() {
                    return self.e("pick expects at least one argument");
                }
                let s = self.next_seed(0);
                let i = ((noise::u01(s) * pos.len() as f32) as usize).min(pos.len() - 1);
                // every choice is compiled to keep the seed sequence stable
                let mut chosen = None;
                for (j, e) in pos.iter().enumerate() {
                    let r = self.expr(e)?;
                    if j == i {
                        chosen = Some(r);
                    }
                }
                Ok(chosen.unwrap())
            }
            _ => {
                if let Some(d) = self.defs.get(name).cloned() {
                    return self.call_def(&d, pos, named);
                }
                let mut cands: Vec<&str> = builtins().collect();
                cands.extend(self.defs.keys().map(String::as_str));
                let hint = suggest(name, cands.into_iter());
                self.e(format!("unknown function '{name}'{hint}"))
            }
        }
    }
}

/// `ramp(t, c0, …, cn)` as a block def: `s` is bound once (a slot), then the two
/// neighbouring stops (picked by `sel`, which clamps) are mixed by its fraction.
fn ramp_def(n: usize, line: usize) -> super::Def {
    use super::Op;
    let v = |x: &str| Expr::Var(x.into());
    let call = |f: &str, a: Vec<Expr>| Expr::Call(f.into(), a, vec![]);
    let stops: Vec<String> = (0..n).map(|i| format!("c{i}")).collect();
    let sel = |i: Expr| {
        let mut a = vec![i];
        a.extend(stops.iter().map(|c| v(c)));
        call("sel", a)
    };
    let s = Expr::Bin(
        Op::Mul,
        Box::new(call("clamp", vec![v("t")])),
        Box::new(Expr::Num((n - 1) as f32)),
    );
    let next = Expr::Bin(Op::Add, Box::new(v("s")), Box::new(Expr::Num(1.0)));
    let mut params = vec![("t".to_string(), None)];
    params.extend(stops.iter().map(|c| (c.clone(), None)));
    super::Def {
        line,
        name: "ramp".into(),
        params,
        locals: vec![(line, "s".into(), s)],
        body: call(
            "mix",
            vec![sel(v("s")), sel(next), call("fract", vec![v("s")])],
        ),
        at: usize::MAX,
    }
}
