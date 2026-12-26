//! Pattern builtins from the registry ([`BRICKS`]).
use super::{konst, Cx, Expr, Prep, Ty, BRICKS, LZ, N, R};

impl Cx {
    /// Pattern builtin ([`BRICKS`]): coordinate, then constant parameters (positional or
    /// named, `seed` last).
    pub(super) fn brick(&mut self, id: u8, pos: &[Expr], named: &[(String, Expr)]) -> R {
        let b = &BRICKS[id as usize];
        let name = b.name;
        // vec2 parameters are named only and evaluated first; the scalar ones (then `seed`)
        // may also be positional
        let mut vecs: Vec<[f32; 2]> = vec![];
        for q in b.params.iter().filter(|q| q.w == 2) {
            let mut v = [q.def; 2];
            if let Some((_, e)) = named.iter().find(|(n, _)| n == q.name) {
                let (a, t, _) = self.num(e, name)?;
                v = match (konst(&a), t) {
                    (Some(k), Ty::V2) if k[..2].iter().all(|x| x.is_finite()) => [k[0], k[1]],
                    (Some(k), Ty::F) if k[0].is_finite() => [k[0], k[0]],
                    _ => return self.e(format!("{name}: '{}' must be a constant vec2", q.name)),
                };
            }
            vecs.push(v.map(|x| q.apply(x)));
        }
        let consts: Vec<(String, Expr)> = named
            .iter()
            .filter(|(n, _)| !b.params.iter().any(|q| q.w == 2 && q.name == n))
            .cloned()
            .collect();
        let mut spec: Vec<(&str, f32)> = b
            .params
            .iter()
            .filter(|q| q.w == 1)
            .map(|q| (q.name, q.def))
            .collect();
        if b.seeded {
            spec.push(("seed", 0.0));
        }
        self.argc(name, pos, 1, 1 + spec.len())?;
        let pr = self.params(name, pos, 1, &consts, &spec)?;
        let (mut si, mut vi) = (0, 0);
        let mut k: Vec<f32> = vec![];
        for q in b.params {
            if q.w == 2 {
                k.extend_from_slice(&vecs[vi]);
                vi += 1;
            } else {
                k.push(q.apply(pr[si]));
                si += 1;
            }
        }
        let (p, t, l) = self.expr(&pos[0])?;
        // rosettes of a vec3 (mesh position): drawn on the surface, no tile
        if t == Ty::V3 && (b.name == "rosettes" || b.name == "voronoi") {
            if self.tile {
                return self.e(format!(
                    "{name}(vec3) draws on the mesh surface: a `tile` texture cannot"
                ));
            }
            self.mesh = true;
            let s = self.next_seed(*pr.last().unwrap() as u32);
            let c = super::Coord {
                p,
                pw: 3,
                sc: [1.0, 1.0],
                per: [0, 0],
                d: [[0.0; 2]; 2],
            };
            return Ok((N::Brick(Box::new(c), id, k.into(), s), Ty::Rec(id, 0), LZ));
        }
        if b.vec2 && t != Ty::V2 {
            return self.e(format!(
                "{name} expects a vec2 coordinate, got {}",
                t.name()
            ));
        }
        let mut c = self.coord(p, t, &l, name, b.periodic.then_some(1))?;
        // the coordinate's derivatives (rows 0, 1): positions in units of p follow it
        let mut out = [l[0], l[1], [0.0; 2]];
        if let Some(f) = b.prep {
            let mut x = Prep {
                k: &mut k,
                c: &mut c,
                l: &l,
                out,
                tile: self.tile,
                fit: [0, 1].map(|i| {
                    (self.wrap[0] && l[i][0].abs() > 1e-4) || (self.wrap[1] && l[i][1].abs() > 1e-4)
                }),
                seed: self.seed,
            };
            if let Err(m) = f(&mut x) {
                return self.e(m);
            }
            out = x.out;
        }
        let s = if b.seeded {
            self.next_seed(*pr.last().unwrap() as u32)
        } else {
            0
        };
        let pi = if b.fold.is_some() {
            self.recs.push(k.clone());
            match u16::try_from(self.recs.len() - 1) {
                Ok(i) => i,
                Err(_) => return self.e("too many pattern calls"),
            }
        } else {
            0
        };
        let ty = if b.scalar() { Ty::F } else { Ty::Rec(id, pi) };
        Ok((N::Brick(Box::new(c), id, k.into(), s), ty, out))
    }
}
