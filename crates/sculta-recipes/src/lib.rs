//! Pictures from recipes: a short `.ftex` text becomes the colour, surface and bump pictures of
//! one material, with a texture set that sculta-texture and sculta-gamedev read.
//!
//! The recipe language and its renderer are Phaired's forma-tex, without its model baking.

pub mod brick;
#[expect(
    clippy::unwrap_used,
    reason = "ported from forma-tex: compiler invariants"
)]
pub mod eval;
pub mod font;
pub mod library;
pub mod natural;
pub mod noise;
pub mod output;
mod par;
pub mod parse;
mod set;
mod util;

pub use set::{bake, sheet, BakeOptions, Material};

use eval::{ev, ev_text, BlurPass, Buf, Compiled, Ctx, Lazy, Ty, N, V};
use output::Images;
use std::cell::Cell;

pub use eval::{builtins, compile, compile_with, extra, Extra, EXTRAS};
pub use parse::{parse, Error};
pub use parse::{Param, Value};

/// The `.ftex` language reference (`sculta-recipes spec`).
pub const SPEC: &str = include_str!("../SPEC.md");
/// Rarely needed details of [`SPEC`]: shape and text options.
pub const SPEC_MORE: &str = include_str!("../SPEC_MORE.md");
/// Recipes for natural materials (leather, rock, bark, marble, sand, grass), on demand.
pub const SPEC_NATURE: &str = include_str!("../SPEC_NATURE.md");

/// Compiles a `.ftex` source for one seed.
pub fn build(src: &str, seed: u32) -> Result<Compiled, Error> {
    compile(&parse(src)?, seed)
}

/// Compiles with overridden `param` values.
pub fn build_with(src: &str, seed: u32, set: &[(String, Value)]) -> Result<Compiled, Error> {
    compile_with(&parse(src)?, seed, set)
}

/// Per-pixel variable values, and the smallest text each one shows (see `Ctx::ink`).
struct Slots {
    v: Vec<Cell<V>>,
    text: Vec<Cell<f32>>,
    ink: Cell<f32>,
    /// Pass that last computed each on-demand slot, and the current pass.
    done: Vec<Cell<u32>>,
    pass: u32,
    /// Mesh inputs of the current sample (surface bakes).
    mesh: [f32; eval::MESH_W],
}

impl Slots {
    fn new(n: usize) -> Self {
        Slots {
            v: vec![Cell::new(eval::Z); n],
            text: vec![Cell::new(f32::INFINITY); n],
            ink: Cell::new(f32::INFINITY),
            done: vec![Cell::new(0); n],
            pass: 0,
            mesh: [0.0; eval::MESH_W],
        }
    }

    /// Starts an evaluation pass: on-demand slots of the previous one are stale.
    fn next_pass(&mut self) {
        self.pass = self.pass.wrapping_add(1);
        if self.pass == 0 {
            for d in &self.done {
                d.set(0);
            }
            self.pass = 1;
        }
    }

    fn get(&self, s: u16) -> V {
        self.v[s as usize].get()
    }

    fn ctx<'a>(
        &'a self,
        c: &'a Compiled,
        uv: [f32; 2],
        px: [u32; 2],
        res: u32,
        blurs: &'a [Buf],
    ) -> Ctx<'a> {
        Ctx {
            uv,
            px,
            slots: &self.v,
            blurs,
            res,
            tile: c.wrap,
            mesh: &self.mesh,
            ink: &self.ink,
            taint: &self.text,
            lazy: Some(Lazy {
                c,
                done: &self.done,
                pass: self.pass,
            }),
        }
    }

    /// Smallest text shown by the given slots.
    fn text_of(&self, slots: impl IntoIterator<Item = u16>) -> f32 {
        slots
            .into_iter()
            .map(|s| self.text[s as usize].get())
            .fold(f32::INFINITY, f32::min)
    }
}

fn run(
    c: &Compiled,
    slots: &mut Slots,
    uv: [f32; 2],
    px: [u32; 2],
    res: u32,
    blurs: &[Buf],
    need: Option<&[bool]>,
) {
    // a pass runs the statements before it that it reads; the outputs run them all
    let upto = need.map_or(c.stmts.len(), |n| n.len());
    let skip = |k: usize, slot: u16| c.lazy[slot as usize] || need.is_some_and(|n| !n[k]);
    // plain pass; `text()` notes in `ink` whether it drew anything at this sample
    slots.ink.set(f32::INFINITY);
    slots.next_pass();
    for (k, (slot, node)) in c.stmts[..upto].iter().enumerate() {
        if skip(k, *slot) {
            continue;
        }
        let v = ev(node, &slots.ctx(c, uv, px, res, blurs));
        slots.v[*slot as usize].set(v);
    }
    for t in &slots.text {
        t.set(f32::INFINITY);
    }
    if slots.ink.get() == f32::INFINITY && !c.blur_text.iter().any(|&b| b) {
        return;
    }
    // some text has ink here: run again, tracking which variables show it (rarer, slower)
    slots.next_pass();
    for (k, ((slot, node), &text)) in c.stmts[..upto].iter().zip(&c.stmt_text).enumerate() {
        if skip(k, *slot) {
            continue;
        }
        let cx = slots.ctx(c, uv, px, res, blurs);
        let v = if text {
            slots.ink.set(f32::INFINITY);
            ev_text(node, &cx)
        } else {
            ev(node, &cx)
        };
        slots.v[*slot as usize].set(v);
        slots.text[*slot as usize].set(if text { slots.ink.get() } else { f32::INFINITY });
    }
}

/// Runs `f` on a thread with a large stack (see `par`): the evaluator recurses deeper than
/// the default stack of a thread holds in unoptimised builds.
pub(crate) fn on_render_pool<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    par::on_large_stack(f)
}

/// Full render at resolution `res` (blur passes, then the supersampled main pass), on a pool
/// of large-stack threads (see `render_pool`).
pub fn render(c: &Compiled, res: u32, aa: u32) -> Images {
    on_render_pool(|| render_here(c, res, aa))
}

/// Largest `emit` value kept (the bake writes values above 1 as an emissive strength).
pub const MAX_EMIT: f32 = 100.0;

fn render_here(c: &Compiled, res: u32, aa: u32) -> Images {
    let bufs = passes(c, res);
    render_rest(c, res, aa, bufs)
}

/// The buffers of the passes (`blur`, `grad`, `dist`, `shadow`) of `c`, at `res`.
fn passes(c: &Compiled, res: u32) -> Vec<Buf> {
    let r = res as usize;
    let mut bufs: Vec<Buf> = Vec::new();
    // passes that read the same variable (`grad(h)` and `shadow(h)`) evaluate it once
    let slot_of = |bp: &BlurPass, text: bool| match bp.node {
        N::Slot(k) if !text => Some((k, bp.w)),
        _ => None,
    };
    let keys: Vec<_> = c
        .blurs
        .iter()
        .zip(&c.blur_text)
        .map(|(bp, &t)| slot_of(bp, t))
        .collect();
    let mut kept: Vec<((u16, u8), Vec<f32>)> = Vec::new();
    for (i, (bp, &bp_text)) in c.blurs.iter().zip(&c.blur_text).enumerate() {
        let ch = bp.w as usize;
        let key = keys[i];
        let hit = key.and_then(|k| kept.iter().position(|e| e.0 == k));
        let (mut data, text) = if let Some(j) = hit {
            (kept[j].1.clone(), f32::INFINITY)
        } else {
            raw_pass(c, i, bp, bp_text, res, &bufs)
        };
        if let Some(k) = key {
            if hit.is_none() && keys[i + 1..].contains(&key) {
                kept.push((k, data.clone()));
            }
            // drop a copy no later pass needs
            kept.retain(|e| keys[i + 1..].contains(&Some(e.0)));
        }
        let ch = if let Some(s) = bp.shadow {
            data = noise::shadow(&data, r, s, c.wrap);
            1
        } else if bp.grad {
            data = noise::gradient(&data, r, res as f32, c.wrap);
            2
        } else if bp.dist {
            data = noise::distance(&data, r, c.wrap);
            1
        } else {
            noise::blur(&mut data, r, ch, bp.radius * res as f32, c.wrap);
            ch
        };
        bufs.push(Buf {
            res: r,
            ch,
            data,
            text,
        });
    }
    bufs
}

/// The input of pass `bp` evaluated over the image (inf and NaN as 0), and the text size it read.
fn raw_pass(
    c: &Compiled,
    i: usize,
    bp: &BlurPass,
    bp_text: bool,
    res: u32,
    bufs: &[Buf],
) -> (Vec<f32>, f32) {
    let r = res as usize;
    let ch = bp.w as usize;
    let rows: Vec<(Vec<f32>, f32)> = crate::par::map(r, |y| {
        let mut slots = Slots::new(c.nslots);
        let mut row = Vec::with_capacity(r * ch);
        let mut text = f32::INFINITY;
        for x in 0..r {
            let uv = [(x as f32 + 0.5) / res as f32, (y as f32 + 0.5) / res as f32];
            run(
                c,
                &mut slots,
                uv,
                [x as u32, y as u32],
                res,
                bufs,
                Some(&c.pass_need[i]),
            );
            let cx = slots.ctx(c, uv, [x as u32, y as u32], res, bufs);
            let v = if bp_text {
                slots.ink.set(f32::INFINITY);
                let v = ev_text(&bp.node, &cx);
                text = text.min(slots.ink.get());
                v
            } else {
                ev(&bp.node, &cx)
            };
            row.extend_from_slice(&v[..ch]);
        }
        (row, text)
    });
    let text = rows.iter().map(|r| r.1).fold(f32::INFINITY, f32::min);
    // an inf or NaN pixel would spread over the whole blur: it counts as 0, like the outputs
    let data: Vec<f32> = rows
        .into_iter()
        .flat_map(|r| r.0)
        .map(|v| if v.is_finite() { v } else { 0.0 })
        .collect();
    (data, text)
}

fn render_rest(
    c: &Compiled,
    res: u32,
    aa: u32,
    bufs: Vec<Buf>,
) -> Images {
    let r = res as usize;

    let aa = aa.max(1);
    let inv = 1.0 / (aa * aa) as f32;
    let nx = c.extras.len();
    type Px = ([f32; 10], Vec<[f32; 3]>);
    let rows: Vec<Vec<Px>> = crate::par::map(r, |y| {
        let mut slots = Slots::new(c.nslots);
        let outputs: Vec<u16> = [
            Some(c.base.0),
            c.rough,
            c.metal,
            c.height,
            c.alpha,
            c.emit.map(|e| e.0),
        ]
        .into_iter()
        .flatten()
        .chain(c.extras.iter().map(|e| e.1))
        .collect();
        let mut text = f32::INFINITY;
        let mut out = Vec::with_capacity(r);
        for x in 0..r {
            let mut acc = [0.0f32; 10];
            let mut accx = vec![[0.0f32; 3]; nx];
            for sy in 0..aa {
                for sx in 0..aa {
                    let uv = [
                        (x as f32 + (sx as f32 + 0.5) / aa as f32) / res as f32,
                        (y as f32 + (sy as f32 + 0.5) / aa as f32) / res as f32,
                    ];
                    run(c, &mut slots, uv, [x as u32, y as u32], res, &bufs, None);
                    // only text that reaches an output map counts for legibility
                    text = text.min(slots.text_of(outputs.iter().copied()));
                    let rgb = |(s, t): (u16, Ty)| {
                        let b = slots.get(s);
                        if t == Ty::F {
                            [b[0], b[0], b[0]]
                        } else {
                            [b[0], b[1], b[2]]
                        }
                    };
                    let [br, bg, bb] = rgb(c.base);
                    let [er, eg, eb] = c.emit.map(rgb).unwrap_or([0.0; 3]);
                    let g = |s: Option<u16>, d: f32| s.map(|s| slots.get(s)[0]).unwrap_or(d);
                    let vals = [
                        br,
                        bg,
                        bb,
                        g(c.rough, 0.5),
                        g(c.metal, 0.0),
                        g(c.height, 0.5),
                        g(c.alpha, 1.0),
                        er,
                        eg,
                        eb,
                    ];
                    for k in 0..10 {
                        acc[k] += vals[k];
                    }
                    for (a, &e) in accx.iter_mut().zip(&c.extras) {
                        let v = rgb((e.1, e.2));
                        for k in 0..3 {
                            a[k] += v[k];
                        }
                    }
                }
            }
            for a in acc.iter_mut().chain(accx.iter_mut().flatten()) {
                *a = if a.is_finite() { *a * inv } else { 0.0 };
            }
            out.push((acc, accx));
        }
        c.record_text(text);
        out
    });
    let (px, pxx): (Vec<[f32; 10]>, Vec<Vec<[f32; 3]>>) = rows.into_iter().flatten().unzip();
    let extras = c
        .extras
        .iter()
        .enumerate()
        .map(|(k, e)| {
            let (lo, hi) = EXTRAS[e.0].range;
            let plane = pxx.iter().map(|p| p[k].map(|v| v.clamp(lo, hi))).collect();
            (e.0, plane)
        })
        .collect();
    Images {
        extras,
        res,
        base: px.iter().map(|p| [p[0], p[1], p[2]]).collect(),
        alpha: c.alpha.map(|_| px.iter().map(|p| p[6]).collect()),
        emit: c.emit.map(|_| {
            px.iter()
                .map(|p| {
                    // above 1: brighter than the colour (glTF emissive strength)
                    [
                        p[7].clamp(0.0, MAX_EMIT),
                        p[8].clamp(0.0, MAX_EMIT),
                        p[9].clamp(0.0, MAX_EMIT),
                    ]
                })
                .collect()
        }),
        rough: px.iter().map(|p| p[3]).collect(),
        metal: px.iter().map(|p| p[4]).collect(),
        height: px.iter().map(|p| p[5]).collect(),
        tile: c.tile,
        wrap: c.wrap,
        bump: c.bump,
    }
}

/// What [`check`] reports about a `.ftex` source.
#[derive(Clone, Debug)]
pub struct Info {
    pub statements: usize,
    pub size: u32,
    pub tile: bool,
    pub aa: u32,
    /// `(name, kind: "num"|"color"|"str", default as text)` of each `param`.
    pub params: Vec<(String, &'static str, String)>,
    /// Likely mistakes that still compile, see [`Compiled::warnings`].
    pub warnings: Vec<String>,
}

impl std::fmt::Display for Info {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "{} statements, size {}{}, aa {}",
            self.statements,
            self.size,
            if self.tile { " tile" } else { "" },
            self.aa
        )?;
        for (n, k, d) in &self.params {
            write!(f, "\n  param {n} ({k}) = {d}")?;
        }
        for w in &self.warnings {
            write!(f, "\n  WARN {w}")?;
        }
        Ok(())
    }
}

/// Compiles without rendering; errors carry the line number and a fix hint.
pub fn check(src: &str) -> Result<Info, String> {
    check_with(src, 1, &[])
}

/// [`check`] for a given seed and param overrides.
pub fn check_with(src: &str, seed: u32, set: &[(String, Value)]) -> Result<Info, String> {
    let prog = parse(src).map_err(|e| e.to_string())?;
    let c = compile_with(&prog, seed, set).map_err(|e| e.to_string())?;
    Ok(Info {
        statements: c.stmts.len(),
        size: c.size,
        tile: c.tile,
        aa: c.aa,
        params: prog
            .params
            .iter()
            .map(|q| (q.name.clone(), q.def.kind(), q.def.text()))
            .collect(),
        warnings: c.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_reports_params_and_errors() {
        let info = check("size 128 tile\nparam usure = 0.5 [0..1]\nbase = rgb(usure)").unwrap();
        assert_eq!((info.size, info.tile, info.params.len()), (128, true, 1));
        assert!(
            info.to_string().contains("param usure (num) = 0.5"),
            "{info}"
        );
        let e = check("base = fmb(pos)").unwrap_err();
        assert!(e.contains("fbm") && e.contains('1'), "{e}");
    }

    #[test]
    fn every_built_in_is_documented() {
        // every built-in (from the registry) is documented, as `name(` or in a list of names
        let words = |t: &str| -> Vec<String> {
            t.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .map(str::to_string)
                .collect()
        };
        let (a, b, c) = (words(SPEC), words(SPEC_MORE), words(SPEC_NATURE));
        for f in builtins() {
            assert!(
                a.iter().chain(&b).chain(&c).any(|w| w == f),
                "SPEC lacks `{f}`"
            );
            // and named in SPEC.md itself, the page agents read, if only in its list of what
            // `tex-more` / `tex-mesh` explain
            assert!(a.iter().any(|w| w == f), "SPEC.md does not name `{f}`");
        }
    }
}
