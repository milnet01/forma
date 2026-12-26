//! What differs between two GLB files, by name and within small tolerances: the meshes, or the clips.

use crate::glb::{idx, Glb};
use crate::rig::{numbered, Path, Rig};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Largest difference that counts as none: lengths and scales, normals, texture places, and other
/// attributes such as colours and bone weights.
const LENGTH: f64 = 2e-5;
const NORMAL: f64 = 0.02;
const PLACE: f64 = 1e-4;
const OTHER: f64 = 0.01;
/// The same for clips: moves, scales and morph weights; turns in radians; seconds.
const MOVE: f32 = 1e-5;
const TURN: f32 = 1e-3;
const TIME: f64 = 1e-6;

/// Both files, each error naming its file.
fn both<T>(a: &Glb, b: &Glb, read: impl Fn(&Glb) -> Result<T, String>) -> Result<(T, T), String> {
    Ok((read(a).map_err(|e| format!("first file: {e}"))?, read(b).map_err(|e| format!("second file: {e}"))?))
}

/// The names in either map, those of one side only reported in `lines`.
fn shared<'a, K: Ord, V>(
    a: &'a BTreeMap<K, V>,
    b: &'a BTreeMap<K, V>,
    label: impl Fn(&K) -> String,
    lines: &mut Vec<String>,
) -> Vec<(&'a K, &'a V, &'a V)> {
    let mut out = Vec::new();
    for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        match (a.get(key), b.get(key)) {
            (Some(x), Some(y)) => out.push((key, x, y)),
            (Some(_), None) => lines.push(format!("{} only in the first file", label(key))),
            _ => lines.push(format!("{} only in the second file", label(key))),
        }
    }
    out
}

/// A mesh node: where it stands, its mesh and the names of its morph targets.
struct Placed {
    world: [f32; 16],
    mesh: Value,
    targets: Vec<String>,
}

fn placed(g: &Glb) -> Result<BTreeMap<String, Placed>, String> {
    let rig = Rig::new(g)?;
    let rest = rig.pose(None, 0.0);
    let names = numbered(rig.meshes.iter().map(|m| m.name.as_str()));
    let nodes = &g.json["nodes"];
    let mut out = BTreeMap::new();
    for (name, m) in names.into_iter().zip(&rig.meshes) {
        let mesh = idx(&nodes[m.node]["mesh"]).ok_or("mesh index")?;
        out.insert(
            name,
            Placed {
                world: rest.world[m.node].to_cols_array(),
                mesh: Value::from(mesh),
                targets: m.target_names.clone(),
            },
        );
    }
    g.start();
    Ok(out)
}

/// The accessors of a primitive by what they hold, morph targets by name.
fn accessors(prim: &Value, targets: &[String]) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let mut take = |attributes: &Value, prefix: &str| {
        for (name, at) in attributes.as_object().into_iter().flatten() {
            out.insert(format!("{prefix}{name}"), at.clone());
        }
    };
    take(&prim["attributes"], "");
    let count = prim["targets"].as_array().map_or(0, Vec::len);
    let names = numbered((0..count).map(|k| targets.get(k).map_or("target", String::as_str)));
    for (target, name) in prim["targets"].as_array().into_iter().flatten().zip(names) {
        take(target, &format!("{name} "));
    }
    out
}

/// What differs between the meshes: one line per mesh.
pub fn compare_meshes(a: &Glb, b: &Glb) -> Result<Vec<String>, String> {
    let (ma, mb) = both(a, b, placed)?;
    let mut lines = Vec::new();
    for (name, x, y) in shared(&ma, &mb, |n| format!("mesh {n}:"), &mut lines) {
        let mut found = Vec::new();
        if x.world.iter().zip(&y.world).any(|(p, q)| f64::from((p - q).abs()) > LENGTH) {
            found.push("placed differently".to_string());
        }
        let prims = |g: &Glb, m: &Value| {
            let mesh = &g.json["meshes"][idx(m).unwrap_or(usize::MAX)];
            mesh["primitives"].as_array().cloned().unwrap_or_default()
        };
        let (pa, pb) = (prims(a, &x.mesh), prims(b, &y.mesh));
        if pa.len() == pb.len() {
            for (k, (p, q)) in pa.iter().zip(&pb).enumerate() {
                let part = if pa.len() > 1 { format!("part {}: ", k + 1) } else { String::new() };
                let said = compare_primitive((a, p, &x.targets), (b, q, &y.targets))?;
                found.extend(said.into_iter().map(|s| format!("{part}{s}")));
            }
        } else {
            found.push(format!("{} and {} parts", pa.len(), pb.len()));
        }
        if !found.is_empty() {
            lines.push(format!("mesh {name}: {}", found.join("; ")));
        }
    }
    Ok(lines)
}

type Side<'a> = (&'a Glb, &'a Value, &'a [String]);

fn compare_primitive((a, p, ta): Side, (b, q, tb): Side) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let read = |g: &Glb, at: &Value| g.read(idx(at).ok_or_else(|| format!("{at} is not an accessor"))?);
    let points = |g: &Glb, prim: &Value| -> Result<usize, String> {
        Ok(read(g, &prim["attributes"]["POSITION"])?.0.len() / 3)
    };
    let (na, nb) = (points(a, p)?, points(b, q)?);
    if na != nb {
        return Ok(vec![format!("{na} and {nb} points")]);
    }
    let (fa, fb) = (a.indices(p, na)?, b.indices(q, nb)?);
    if fa.len() != fb.len() {
        found.push(format!("{} and {} faces", fa.len() / 3, fb.len() / 3));
    } else if fa != fb {
        let other = fa.chunks(3).zip(fb.chunks(3)).filter(|(x, y)| x != y).count();
        found.push(format!("{other} faces join other points"));
    }
    let (xa, xb) = (accessors(p, ta), accessors(q, tb));
    for (name, ia, ib) in shared(&xa, &xb, String::clone, &mut found) {
        let ((va, ca), (vb, cb)) = (read(a, ia)?, read(b, ib)?);
        if va.len() != vb.len() || ca != cb {
            found.push(format!("{name} has another size"));
            continue;
        }
        let kind = name.rsplit(' ').next().unwrap_or(name);
        let limit = match kind {
            "POSITION" => LENGTH,
            "NORMAL" | "TANGENT" => NORMAL,
            _ if kind.starts_with("TEXCOORD") => PLACE,
            _ if kind.starts_with("JOINTS") => 0.0,
            _ => OTHER,
        };
        let differ = va.iter().zip(&vb).any(|(x, y)| x != y && ((x - y).abs() > limit || (x - y).is_nan()));
        if differ {
            let worst = va.iter().zip(&vb).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max);
            found.push(format!("{name} by up to {worst:.2e}"));
        }
    }
    let material = |g: &Glb, prim: &Value| idx(&prim["material"]).map(|m| g.json["materials"][m].clone());
    if material(a, p) != material(b, q) {
        found.push("another material".into());
    }
    Ok(found)
}

/// What differs between the clips: one line per clip.
pub fn compare_clips(a: &Glb, b: &Glb) -> Result<Vec<String>, String> {
    let (ra, rb) = both(a, b, Rig::new)?;
    let clips = |rig: &Rig| -> BTreeMap<String, usize> {
        numbered(rig.clips.iter().map(|c| c.name.as_str())).into_iter().zip(0..).collect()
    };
    let (ca, cb) = (clips(&ra), clips(&rb));
    let (na, nb) = (Moving::new(&ra), Moving::new(&rb));
    let mut lines = Vec::new();
    for (name, &ia, &ib) in shared(&ca, &cb, |n| format!("clip {n}:"), &mut lines) {
        let (x, y) = (&ra.clips[ia], &rb.clips[ib]);
        let mut found = Vec::new();
        if (x.t0 - y.t0).abs() > TIME || (x.t1 - y.t1).abs() > TIME {
            found.push(format!("runs {:.3} to {:.3} s and {:.3} to {:.3} s", x.t0, x.t1, y.t0, y.t1));
        }
        let (xs, ys) = (na.channels(&ra, ia), nb.channels(&rb, ib));
        let label = |(node, path): &(&str, Path)| format!("{node} {}", word(*path));
        for (key, &p, &q) in shared(&xs, &ys, label, &mut found) {
            let (p, q) = (&x.channels[p], &y.channels[q]);
            if p.ncomp != q.ncomp || (key.1 == Path::W && ra.target_names(p.node) != rb.target_names(q.node)) {
                found.push(format!("{} has other morph targets", key.0));
                continue;
            }
            if let Some((worst, time)) = worst(p, q) {
                found.push(format!("{} by up to {worst:.2e} at {time:.3} s", label(key)));
            }
        }
        if !found.is_empty() {
            lines.push(format!("clip {name}: {}", found.join("; ")));
        }
    }
    Ok(lines)
}

fn word(path: Path) -> &'static str {
    match path {
        Path::T => "position",
        Path::R => "rotation",
        Path::S => "scale",
        Path::W => "morph weights",
    }
}

/// The node names of a file, made different from each other.
struct Moving(Vec<String>);

impl Moving {
    fn new(rig: &Rig) -> Self {
        Self(numbered(rig.nodes.iter().map(|n| n.name.as_str())))
    }

    /// The channels of a clip by what they move. The last of two that move the same thing wins, as
    /// it does when the clip plays.
    fn channels(&self, rig: &Rig, clip: usize) -> BTreeMap<(&str, Path), usize> {
        let channels = rig.clips[clip].channels.iter().enumerate();
        channels.map(|(i, c)| ((self.0[c.node].as_str(), c.path), i)).collect()
    }
}

/// The largest difference past the tolerance and when it happens, looking at every key of both
/// channels and halfway between them.
fn worst(p: &crate::rig::Channel, q: &crate::rig::Channel) -> Option<(f32, f64)> {
    let mut times: Vec<f64> = p.times.iter().chain(&q.times).copied().collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let between: Vec<f64> = times.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
    let (mut x, mut y) = (vec![0.0; p.ncomp], vec![0.0; p.ncomp]);
    let mut worst: Option<(f32, f64)> = None;
    for time in times.into_iter().chain(between) {
        p.sample(time, &mut x);
        q.sample(time, &mut y);
        let far = |sign: f32| x.iter().zip(&y).map(|(a, b)| (a - sign * b).abs()).fold(0.0, f32::max);
        // A rotation and its negative are the same turn, twice as wide as the numbers differ.
        let (off, limit) = if p.path == Path::R { (2.0 * far(1.0).min(far(-1.0)), TURN) } else { (far(1.0), MOVE) };
        if off > limit && worst.is_none_or(|w| off > w.0) {
            worst = Some((off, time));
        }
    }
    worst
}
