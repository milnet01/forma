//! Which slots are evaluated lazily (only under a condition) and which may show text.
use super::{BlurPass, TextSrc, N};

/// Longest chain of on-demand slots computed inside one another (bounds the recursion).
pub(super) const LAZY_DEPTH: u16 = 32;

/// Slots computed on demand: those no output, blur pass or other on-demand-free statement
/// reads outside a `sel` choice. A `sel` evaluates only the choice each pixel picks, so the
/// statements feeding the other choices (a symbol per reel cell, say) are skipped there
/// instead of being computed for every sample. Unread statements are never computed.
pub(super) fn lazy_slots(
    stmts: &[(u16, N)],
    blurs: &[BlurPass],
    roots: &[u16],
    nslots: usize,
) -> Vec<bool> {
    let mut eager = vec![false; nslots];
    for &s in roots {
        eager[s as usize] = true;
    }
    let mark = |eager: &mut Vec<bool>, n: &N| {
        each_slot(n, false, &mut |r, cond| {
            if !cond {
                eager[r as usize] = true;
            }
        })
    };
    for bp in blurs {
        mark(&mut eager, &bp.node);
    }
    // a statement reads only earlier slots: one backward pass settles every reader first
    for (s, n) in stmts.iter().rev() {
        if eager[*s as usize] {
            mark(&mut eager, n);
        }
    }
    let mut depth = vec![0u16; nslots];
    for (s, n) in stmts {
        let s = *s as usize;
        if eager[s] {
            continue;
        }
        let mut d = 0;
        each_slot(n, false, &mut |r, _| d = d.max(depth[r as usize]));
        if d >= LAZY_DEPTH {
            eager[s] = true;
        } else {
            depth[s] = d + 1;
        }
    }
    eager.into_iter().map(|e| !e).collect()
}

/// Per blur pass, per statement before it: the statement computes a value the pass reads
/// (directly or through other statements). A pass runs only those, not the whole prefix.
pub(super) fn pass_needs(stmts: &[(u16, N)], blurs: &[BlurPass], nslots: usize) -> Vec<Vec<bool>> {
    blurs
        .iter()
        .map(|bp| {
            let mut live = vec![false; nslots];
            each_slot(&bp.node, false, &mut |r, _| live[r as usize] = true);
            let mut need = vec![false; bp.stmt];
            for (k, (s, n)) in stmts[..bp.stmt].iter().enumerate().rev() {
                if live[*s as usize] {
                    need[k] = true;
                    // an earlier assignment of the same variable matters only if this one reads it
                    live[*s as usize] = false;
                    each_slot(n, false, &mut |r, _| live[r as usize] = true);
                }
            }
            need
        })
        .collect()
}

/// Calls `f(slot, in_choice)` for every slot `n` reads; `in_choice` when the read sits in a
/// `sel` choice, evaluated only at the pixels that pick it.
pub(super) fn each_slot<F: FnMut(u16, bool)>(n: &N, cond: bool, f: &mut F) {
    match n {
        N::Slot(s) => f(*s, cond),
        N::Const(_) | N::Uv | N::Pos(_) | N::Mesh(..) | N::Gauss(_) | N::Bayer(_) | N::Blur(..) => {
        }
        N::Noise(c, ..) | N::Brick(c, ..) | N::Warp(c, ..) => each_slot(&c.p, cond, f),
        N::Sel(i, o, _) => {
            each_slot(i, cond, f);
            for x in o {
                each_slot(&x.0, true, f);
            }
        }
        N::Un(_, a, _)
        | N::Swz(a, ..)
        | N::Length(a, _)
        | N::Lum(a)
        | N::Hash(a, ..)
        | N::Stripes(a, ..) => each_slot(a, cond, f),
        N::Bi(_, a, b, ..) | N::Dot(a, b, _) => {
            each_slot(a, cond, f);
            each_slot(b, cond, f);
        }
        N::Tri(_, a, ..) => {
            for x in a.iter() {
                each_slot(x, cond, f);
            }
        }
        N::Gather(v) => {
            for x in v {
                each_slot(&x.0, cond, f);
            }
        }
        // every argument is read at every sample (no branch)
        N::Sd(s) => {
            for x in s.a.iter() {
                each_slot(x, cond, f);
            }
        }
        N::Text(t) => {
            match &t.src {
                TextSrc::Fixed(..) => {}
                TextSrc::Num(n) | TextSrc::Pick(n, _) => each_slot(n, cond, f),
            }
            each_slot(&t.p, cond, f);
            each_slot(&t.at, cond, f);
            if let Some(r) = &t.rot {
                each_slot(r, cond, f);
            }
            if let Some((n, _)) = &t.fit {
                each_slot(n, cond, f);
            }
        }
    }
}

/// Which statements and blur passes may show text (conservative: a variable may show text if
/// any of its assignments may).
pub(super) fn text_flow(
    stmts: &[(u16, N)],
    blurs: &[BlurPass],
    nslots: usize,
) -> (Vec<bool>, Vec<bool>) {
    let mut slot = vec![false; nslots];
    let mut blur = vec![false; blurs.len()];
    loop {
        let mut changed = false;
        for (s, n) in stmts {
            if !slot[*s as usize] && may_show_text(n, &slot, &blur) {
                slot[*s as usize] = true;
                changed = true;
            }
        }
        for (k, bp) in blurs.iter().enumerate() {
            if !blur[k] && may_show_text(&bp.node, &slot, &blur) {
                blur[k] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let stmt = stmts
        .iter()
        .map(|(_, n)| may_show_text(n, &slot, &blur))
        .collect();
    (stmt, blur)
}

/// `n` may show text: it contains `text()`, or reads a variable or blur that may (noise
/// coordinates excluded: they displace, they do not draw).
pub(super) fn may_show_text(n: &N, slot: &[bool], blur: &[bool]) -> bool {
    let m = |n: &N| may_show_text(n, slot, blur);
    match n {
        N::Text(_) => true,
        N::Slot(s) => slot[*s as usize],
        N::Blur(k, _) => blur[*k as usize],
        N::Const(_)
        | N::Uv
        | N::Pos(_)
        | N::Mesh(..)
        | N::Noise(..)
        | N::Brick(..)
        | N::Warp(..)
        | N::Gauss(_)
        | N::Bayer(_) => false,
        N::Sel(i, o, _) => m(i) || o.iter().any(|x| m(&x.0)),
        N::Un(_, a, _)
        | N::Swz(a, ..)
        | N::Length(a, _)
        | N::Lum(a)
        | N::Hash(a, ..)
        | N::Stripes(a, ..) => m(a),
        N::Bi(_, a, b, ..) | N::Dot(a, b, _) => m(a) || m(b),
        N::Tri(_, a, ..) => a.iter().any(m),
        N::Gather(v) => v.iter().any(|x| m(&x.0)),
        N::Sd(s) => s.a.iter().any(m),
    }
}
