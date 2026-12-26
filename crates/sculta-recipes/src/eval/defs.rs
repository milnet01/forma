//! Hidden slots, strings, user functions (`def`) and unrolled loops.
use super::{
    int_text, keep_sc, konst, reserved, sel_idx, Bound, Cx, Def, Error, Expr, Lin, Rec, Saved,
    StrV, Ty, Var, F2, LZ, MAX_DEF_NESTING, MAX_SLOTS, MAX_STR_VISITS, MAX_UNROLL, N, R, Z,
};
use std::rc::Rc;

impl Cx {
    /// Stores a per-pixel value in a hidden slot (evaluated once, read afterwards).
    pub(super) fn let_slot(&mut self, n: N) -> Result<u16, Error> {
        if let N::Slot(s) = n {
            return Ok(s);
        }
        if self.nslots >= MAX_SLOTS {
            return self.e("program too large after expansion (too many slots)");
        }
        let slot = self.nslots;
        self.nslots += 1;
        self.out.push((slot, n));
        Ok(slot)
    }

    pub(super) fn is_str(&self, e: &Expr) -> bool {
        self.is_str_d(e, 0)
    }

    /// `e` is a string: literal, string variable, `sel` with a string choice, or a call of a
    /// def whose body is one (a parameter counting as a string when its argument is).
    pub(super) fn is_str_d(&self, e: &Expr, depth: usize) -> bool {
        // a def calling itself several times would branch without end before it is refused
        self.str_visits.set(self.str_visits.get().saturating_add(1));
        if self.str_visits.get() > MAX_STR_VISITS {
            return false;
        }
        match e {
            Expr::Str(_) => true,
            Expr::Var(v) => self.strs.contains_key(v),
            Expr::Call(f, pos, _) if f == "sel" => {
                pos.iter().skip(1).any(|a| self.is_str_d(a, depth))
            }
            Expr::Call(f, pos, named) if depth < MAX_DEF_NESTING => {
                let Some(d) = self.defs.get(f) else {
                    return false;
                };
                let arg_str = |p: &str| {
                    let i = d.params.iter().position(|q| q.0 == p);
                    let a = i.and_then(|i| {
                        pos.get(i)
                            .or_else(|| named.iter().find(|n| n.0 == p).map(|n| &n.1))
                            .or(d.params[i].1.as_ref())
                    });
                    a.is_some_and(|a| self.is_str_d(a, depth + 1))
                };
                fn body_str(
                    cx: &Cx,
                    b: &Expr,
                    arg_str: &dyn Fn(&str) -> bool,
                    depth: usize,
                ) -> bool {
                    match b {
                        Expr::Var(v) if arg_str(v) => true,
                        Expr::Call(f, pos, _) if f == "sel" => {
                            pos.iter().skip(1).any(|a| body_str(cx, a, arg_str, depth))
                        }
                        _ => cx.is_str_d(b, depth + 1),
                    }
                }
                body_str(self, &d.body, &arg_str, depth)
            }
            _ => false,
        }
    }

    /// String expression: literal, string variable, or `sel(i, "a", "b", ...)` (constant
    /// index: chosen now; otherwise chosen per pixel in text()).
    pub(super) fn str_val(&mut self, e: &Expr) -> Result<Option<StrV>, Error> {
        match e {
            Expr::Str(s) => Ok(Some(StrV::One(s.clone()))),
            Expr::Var(v) => Ok(self.strs.get(v).cloned()),
            Expr::Call(f, pos, named) if f != "sel" && self.is_str(e) => {
                let Some(d) = self.defs.get(f).cloned() else {
                    return Ok(None);
                };
                self.call_def_with(&d, pos, named, |cx, b| cx.str_val(b))
            }
            Expr::Call(f, pos, named) if f == "sel" && named.is_empty() && self.is_str(e) => {
                let mut opts = vec![];
                for a in &pos[1..] {
                    match self.str_val(a)? {
                        Some(StrV::One(s)) => opts.push(s),
                        Some(StrV::Pick(..)) => {
                            return self.e("sel: a choice cannot be a per-pixel string");
                        }
                        None => {
                            let (n, t, _) = self.expr(a)?;
                            match (konst(&n), t) {
                                (Some(k), Ty::F) => opts.push(int_text(k[0])),
                                _ => {
                                    return self.e(
                                        "sel: with strings, the other choices must be strings or numeric constants",
                                    );
                                }
                            }
                        }
                    }
                }
                let (i, ti, _) = self.num(&pos[0], "sel")?;
                if ti != Ty::F {
                    return self.e(format!("sel: the index must be a float, got {}", ti.name()));
                }
                if let Some(k) = konst(&i) {
                    let k = sel_idx(k[0], opts.len());
                    return Ok(Some(StrV::One(opts.swap_remove(k))));
                }
                Ok(Some(StrV::Pick(self.let_slot(i)?, opts)))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn bind(&mut self, name: &str, b: Bound) -> Saved {
        let old = self.take(name);
        let name = name.to_string();
        match b {
            Bound::V(v) => {
                self.vars.insert(name, v);
            }
            Bound::S(s) => {
                self.strs.insert(name, s);
            }
            Bound::R(r) => {
                self.records.insert(name, r);
            }
        }
        old
    }

    /// Removes the binding of `name`, returned for [`Cx::unbind`].
    fn take(&mut self, name: &str) -> Saved {
        (
            self.vars.remove(name),
            self.strs.remove(name),
            self.records.remove(name),
        )
    }

    /// Binds a parameter or local of the def being expanded (undone when it returns).
    fn bind_local(&mut self, name: &str, b: Bound) {
        let old = self.bind(name, b);
        if let Some(f) = self.frames.last_mut() {
            f.push((name.to_string(), old));
        }
    }

    pub(super) fn unbind(&mut self, name: &str, old: Saved) {
        self.vars.remove(name);
        self.strs.remove(name);
        self.records.remove(name);
        if let Some(v) = old.0 {
            self.vars.insert(name.to_string(), v);
        }
        if let Some(s) = old.1 {
            self.strs.insert(name.to_string(), s);
        }
        if let Some(r) = old.2 {
            self.records.insert(name.to_string(), r);
        }
    }

    /// Whether `e` is a record: `{...}`, a record variable, or a call of a def returning one.
    pub(super) fn is_rec(&self, e: &Expr) -> bool {
        match e {
            Expr::Rec(_) => true,
            Expr::Var(n) => self.records.contains_key(n),
            Expr::Call(n, ..) => self.defs.get(n).is_some_and(|d| self.returns_rec(d, 0)),
            _ => false,
        }
    }

    /// Whether the body of `d` is a record: a `{...}`, a call of a def returning one, or a local
    /// holding one (`def oak(p) = flatsawn(p*2)`).
    fn returns_rec(&self, d: &Def, depth: usize) -> bool {
        let mut e = &d.body;
        // `return w` of a local `w = ...`: the local's expression decides
        let mut before = d.locals.len();
        while let Expr::Var(n) = e {
            // the value a name had when it was read: an earlier line's, so this always ends
            match d.locals[..before].iter().rposition(|l| &l.1 == n) {
                Some(i) => (e, before) = (&d.locals[i].2, i),
                None => return false,
            }
        }
        match e {
            Expr::Rec(_) => true,
            Expr::Call(n, ..) if depth < MAX_DEF_NESTING => self
                .defs
                .get(n)
                .is_some_and(|c| c.name != d.name && self.returns_rec(c, depth + 1)),
            _ => false,
        }
    }

    /// Compiles a record: each field once, as a def argument (unread fields cost nothing at bake).
    pub(super) fn record(&mut self, e: &Expr) -> Result<Rec, Error> {
        match e {
            Expr::Rec(items) => {
                let mut fs = Vec::with_capacity(items.len());
                for (n, x) in items {
                    if self.is_rec(x) {
                        return self.e(format!("field '{n}': a record cannot hold a record"));
                    }
                    let b = self.arg(x)?;
                    fs.push((n.clone(), b));
                }
                Ok(Rc::new(fs))
            }
            Expr::Var(n) => Ok(Rc::clone(&self.records[n])),
            Expr::Call(n, pos, named) => {
                let d = self.defs[n].clone();
                self.call_def_with(&d, pos, named, |cx, b| cx.record(b))
            }
            _ => self.e("expected a record"),
        }
    }

    /// Field `f` of the record `e`, as an expression value.
    pub(super) fn rec_field(&mut self, e: &Expr, f: &str) -> R {
        let r = self.record(e)?;
        let Some((_, b)) = r.iter().find(|x| x.0 == f) else {
            let list: Vec<&str> = r.iter().map(|x| x.0.as_str()).collect();
            return self.e(format!("unknown field '{f}' (fields: {})", list.join(", ")));
        };
        match b {
            Bound::V(v) => Ok(match v.k {
                Some(k) => (N::Const(k), v.ty, LZ),
                None => (N::Slot(v.slot), v.ty, v.lin),
            }),
            Bound::S(_) => self.e(format!("field '{f}' is a string: only valid in text()")),
            Bound::R(_) => self.e(format!("field '{f}' is a record")),
        }
    }

    /// Def argument, compiled once: constant, string, or hidden slot.
    pub(super) fn arg(&mut self, e: &Expr) -> Result<Bound, Error> {
        if self.is_rec(e) {
            return Ok(Bound::R(self.record(e)?));
        }
        if let Some(s) = self.str_val(e)? {
            return Ok(Bound::S(s));
        }
        let (n, ty, lin) = self.expr(e)?;
        let k = konst(&n);
        let slot = if k.is_some() { 0 } else { self.let_slot(n)? };
        Ok(Bound::V(Var { slot, ty, lin, k }))
    }

    /// Call of a user function: arguments bound, then the body compiled in place.
    pub(super) fn call_def(&mut self, d: &Def, pos: &[Expr], named: &[(String, Expr)]) -> R {
        self.call_def_with(d, pos, named, |cx, b| cx.expr(b))
    }

    /// Binds the arguments of `d`, then compiles its body with `body`.
    pub(super) fn call_def_with<T>(
        &mut self,
        d: &Def,
        pos: &[Expr],
        named: &[(String, Expr)],
        body: impl FnOnce(&mut Self, &Expr) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let name = &d.name;
        if self.stack.iter().any(|n| n == name) {
            return self.e(format!("def {name}: recursion is not allowed"));
        }
        if self.stack.len() >= MAX_DEF_NESTING {
            return self.e(format!(
                "def {name}: calls nested too deeply (more than {MAX_DEF_NESTING} defs)"
            ));
        }
        if pos.len() > d.params.len() {
            return self.e(format!(
                "{name}(): too many arguments ({} max)",
                d.params.len()
            ));
        }
        let mut vals: Vec<Option<Bound>> = d.params.iter().map(|_| None).collect();
        for (i, e) in pos.iter().enumerate() {
            vals[i] = Some(self.arg(e)?);
        }
        for (n, e) in named {
            let Some(i) = d.params.iter().position(|q| &q.0 == n) else {
                let list: Vec<&str> = d.params.iter().map(|q| q.0.as_str()).collect();
                return self.e(format!(
                    "{name}(): unknown argument '{n}' (valid: {})",
                    list.join(", ")
                ));
            };
            if vals[i].is_some() {
                return self.e(format!("{name}(): argument '{n}' given twice"));
            }
            vals[i] = Some(self.arg(e)?);
        }
        let line = self.line;
        self.stack.push(name.clone());
        // the caller's parameters and locals are out of scope: what they hid comes back
        let outer = self.frames.last().cloned().unwrap_or_default();
        // in reverse: a name bound twice in that frame ends at what its first binding hid
        let hidden: Vec<(String, Saved)> = outer
            .into_iter()
            .rev()
            .map(|(n, old)| {
                let cur = self.take(&n);
                self.unbind(&n, old);
                (n, cur)
            })
            .collect();
        self.frames.push(vec![]);
        let mut r: Result<(), Error> = Ok(());
        // defaults are evaluated after the previous parameters are bound
        for ((pn, dflt), v) in d.params.iter().zip(vals) {
            let b = match (v, dflt) {
                (Some(b), _) => Ok(b),
                (None, Some(e)) => self.arg(e),
                (None, None) => self.e(format!("{name}(): missing argument '{pn}'")),
            };
            match b {
                Ok(b) => self.bind_local(pn, b),
                Err(e) => {
                    r = Err(e);
                    break;
                }
            }
        }
        // block def: locals in order, each one sees the parameters and the previous locals
        if r.is_ok() {
            for (ln, n, e) in &d.locals {
                self.line = *ln;
                if reserved(n) {
                    r = self.e(format!("'{n}' is reserved, pick another name"));
                    break;
                }
                match self.arg(e) {
                    Ok(b) => self.bind_local(n, b),
                    Err(e) => {
                        r = Err(e);
                        break;
                    }
                }
            }
        }
        let r = r.and_then(|_| {
            self.line = d.line;
            body(self, &d.body)
        });
        self.line = line;
        self.stack.pop();
        for (n, old) in self.frames.pop().unwrap_or_default().into_iter().rev() {
            self.unbind(&n, old);
        }
        for (n, cur) in hidden.into_iter().rev() {
            self.unbind(&n, cur);
        }
        r.map_err(|mut e| {
            if e.line == d.line && d.line != line {
                e.msg = format!("{} (in {name}(), called at line {line})", e.msg);
            }
            e
        })
    }

    /// sum/prod/min/max(i, a..b, expr): unrolled at compile time, i constant per iteration.
    pub(super) fn reduce(&mut self, name: &str, pos: &[Expr]) -> R {
        let (Expr::Var(v), Expr::Range(a, b)) = (&pos[0], &pos[1]) else {
            return self.e(format!(
                "{name}(i, a..b, expression): the 1st argument is the index name"
            ));
        };
        if matches!(v.as_str(), "uv" | "pos") {
            return self.e(format!("'{v}' is reserved, pick another index name"));
        }
        let bound = |cx: &mut Cx, e: &Expr| -> Result<i64, Error> {
            let (n, t, _) = cx.expr(e)?;
            match (konst(&n), t) {
                (Some(k), Ty::F) if k[0].is_finite() => Ok(k[0].round() as i64),
                _ => cx.e(format!("{name}: the bounds a..b must be constants")),
            }
        };
        let (lo, hi) = (bound(self, a)?, bound(self, b)?);
        if hi <= lo {
            return self.e(format!("{name}: empty range {lo}..{hi} (b excluded)"));
        }
        self.unrolled = self.unrolled.saturating_add((hi - lo).min(1 << 20) as u32);
        if hi - lo > 256 || self.unrolled > MAX_UNROLL {
            return self.e(format!(
                "{name}: too many iterations (256 max per reduction, {MAX_UNROLL} in total)"
            ));
        }
        let f = match name {
            "sum" => F2::Add,
            "prod" => F2::Mul,
            "max" => F2::Max,
            _ => F2::Min,
        };
        let mut acc: Option<(N, Ty, Lin)> = None;
        for i in lo..hi {
            let mut c = Z;
            c[0] = i as f32;
            let var = Var {
                slot: 0,
                ty: Ty::F,
                lin: LZ,
                k: Some(c),
            };
            let old = self.bind(v, Bound::V(var));
            let r = self.num(&pos[2], name);
            self.unbind(v, old);
            let r = r?;
            acc = Some(match acc {
                None => r,
                Some(a) => {
                    let mut x = self.bin(f, a, r)?;
                    x.2 = if matches!(f, F2::Min | F2::Max) {
                        keep_sc(x.2, x.1)
                    } else {
                        LZ
                    };
                    x
                }
            });
        }
        Ok(acc.unwrap())
    }
}
