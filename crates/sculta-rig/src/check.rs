//! Faults of a mesh that show up once it bends: holes, loose points, faces that cut through others.

use crate::geom::Bvh;
use crate::rig::{numbered, Rig};
use glam::Vec3;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// What a mesh is measured by, in the order shown.
const COUNTS: [&str; 9] =
    ["verts", "tris", "seams", "open", "non_manifold", "loose", "degenerate", "flipped", "intersect"];
/// Those that are faults. `open` is not: clothes and hair are often open.
const FAULTS: [&str; 5] = ["non_manifold", "loose", "degenerate", "flipped", "intersect"];
const WELD: f32 = 1e-5;
const MIN_AREA: f64 = 1e-10;
/// Furthest a point may lie from the middle; beyond it points merge by rounding.
const MAX_REACH: f32 = 1e9;
/// Most boxes and pairs of faces looked at for all meshes of a file.
const MAX_STEPS: u64 = 2_000_000_000;

/// Merge vertices closer than `WELD`; returns the representative of each vertex.
fn weld(pos: &[Vec3]) -> Vec<usize> {
    let cell = |p: Vec3| [p.x, p.y, p.z].map(|x| (x / WELD).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut rep = vec![0; pos.len()];
    for (i, &p) in pos.iter().enumerate() {
        let c = cell(p);
        let mut found: Option<usize> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &j in grid
                        .get(&[
                            c[0].saturating_add(dx),
                            c[1].saturating_add(dy),
                            c[2].saturating_add(dz),
                        ])
                        .into_iter()
                        .flatten()
                    {
                        if pos[j].distance(p) <= WELD && found.is_none_or(|f| j < f) {
                            found = Some(j);
                        }
                    }
                }
            }
        }
        rep[i] = found.map_or(i, |j| rep[j]);
        if found.is_none() {
            grid.entry(c).or_default().push(i);
        }
    }
    rep
}

fn health(pos: &[Vec3], tris: &[[u32; 3]], steps: &mut u64) -> Result<Value, String> {
    if pos.iter().any(|p| !p.is_finite() || p.abs().max_element() > MAX_REACH) {
        return Err(format!("a point is not a number, or further out than {MAX_REACH:e}"));
    }
    let rep = weld(pos);
    let mut used: Vec<usize> = rep.clone();
    used.sort_unstable();
    used.dedup();
    // faces the weld makes identical (parts stacked at rest) are one face, as BMesh's remove_doubles leaves them
    let mut seen = std::collections::HashSet::new();
    let welded = || tris.iter().map(|t| t.map(|i| rep[i as usize] as u32));
    let whole = |t: &[u32; 3]| t[0] != t[1] && t[1] != t[2] && t[0] != t[2];
    let collapsed = welded().filter(|t| !whole(t)).count();
    let faces: Vec<[u32; 3]> = welded()
        .filter(whole)
        .filter(|t| {
            let mut k = *t;
            k.sort_unstable();
            seen.insert(k)
        })
        .collect();
    // directed edges per undirected edge: (face count, how many run low -> high)
    let mut edges: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
    let mut linked = vec![false; pos.len()];
    for t in &faces {
        for k in 0..3 {
            let (p, q) = (t[k], t[(k + 1) % 3]);
            linked[p as usize] = true;
            let e = edges.entry((p.min(q), p.max(q))).or_insert((0, 0));
            e.0 += 1;
            e.1 += u32::from(p < q);
        }
    }
    let thin = faces
        .iter()
        .filter(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize].as_dvec3());
            (b - a).cross(c - a).length() / 2.0 < MIN_AREA
        })
        .count();
    let intersect = Bvh::new(pos, &faces)
        .self_cuts(steps)
        .ok_or("too many faces lie on top of each other to check")?;
    Ok(json!({
        "verts": used.len(), "tris": faces.len(), "seams": pos.len() - used.len(),
        "non_manifold": edges.values().filter(|e| e.0 > 2).count(),
        "open": edges.values().filter(|e| e.0 == 1).count(),
        "loose": used.iter().filter(|&&v| !linked[v]).count(),
        "degenerate": thin + collapsed,
        "flipped": edges.values().filter(|e| e.0 == 2 && e.1 != 1).count(),
        "intersect": intersect,
    }))
}

/// Look for faults in every mesh, at rest: one line per mesh. With `before`, one line more per
/// fault that grew, and `false`.
pub fn check(rig: &Rig, before: Option<&Rig>) -> Result<(Vec<String>, bool), String> {
    let now = report(rig)?;
    let mut lines = vec![format!(
        "{:32}{}",
        "mesh",
        COUNTS.iter().map(|c| format!("{c:>14}")).collect::<String>()
    )];
    for (name, row) in &now {
        let cells: String = COUNTS.iter().map(|c| format!("{:>14}", row[c].to_string())).collect();
        lines.push(format!("{name:32}{cells}"));
    }
    let Some(before) = before.map(report).transpose()? else {
        return Ok((lines, true));
    };
    let mut worse = 0;
    for (name, row) in &now {
        for fault in FAULTS {
            let count = |v: Option<&Value>| v.and_then(|r| r[fault].as_u64()).unwrap_or(0);
            let (was, is) = (count(before.get(name)), count(Some(row)));
            if is > was {
                worse += 1;
                lines.push(format!("WORSE {name}: {fault} {was} -> {is}"));
            }
        }
    }
    Ok((lines, worse == 0))
}

/// The counts of each mesh by name. Meshes of one name are numbered.
fn report(rig: &Rig) -> Result<BTreeMap<String, Value>, String> {
    let rest = rig.pose(None, 0.0);
    let names = numbered(rig.meshes.iter().map(|m| m.name.as_str()));
    let mut steps = MAX_STEPS;
    let count = |(i, name): (usize, String)| {
        let row = health(&rig.stored_shape(i, &rest), &rig.meshes[i].tris, &mut steps);
        row.map(|row| (name.clone(), row)).map_err(|e| format!("mesh {name}: {e}"))
    };
    names.into_iter().enumerate().map(count).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failed step fails the test")]
    use super::*;

    #[test]
    fn weld_and_health_of_a_split_cube() {
        // a unit cube whose vertices are all duplicated per face (UV-seam style): welds back to 8 verts, 12 tris, closed
        let corner =
            |i: usize| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32);
        let quads = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        let (mut pos, mut tris) = (Vec::new(), Vec::new());
        for q in quads {
            let b = pos.len() as u32;
            pos.extend(q.iter().map(|&i| corner(i)));
            tris.extend([[b, b + 1, b + 2], [b, b + 2, b + 3]]);
        }
        let h = health(&pos, &tris, &mut 1_000_000).unwrap();
        assert_eq!(
            (h["verts"].as_u64(), h["tris"].as_u64(), h["seams"].as_u64()),
            (Some(8), Some(12), Some(16))
        );
        assert_eq!(h["open"].as_u64(), Some(0));
        assert_eq!(h["non_manifold"].as_u64(), Some(0));
        assert_eq!(h["intersect"].as_u64(), Some(0));
        // a second cube stacked on the first (copies at rest): its faces weld onto the first's and drop out
        let mut stacked = (pos.clone(), tris.clone());
        stacked.0.extend(pos.iter().copied());
        stacked
            .1
            .extend(tris.iter().map(|t| t.map(|i| i + pos.len() as u32)));
        let h2 = health(&stacked.0, &stacked.1, &mut 1_000_000).unwrap();
        assert_eq!(
            (h2["tris"].as_u64(), h2["non_manifold"].as_u64()),
            (Some(12), Some(0))
        );
        // faces of the first quad wind the other way: edges shared with neighbours stop being contiguous
        let mut flipped = tris.clone();
        flipped[0].swap(1, 2);
        flipped[1].swap(1, 2);
        assert!(health(&pos, &flipped, &mut 1_000_000).unwrap()["flipped"].as_u64().unwrap() > 0);
    }
}
