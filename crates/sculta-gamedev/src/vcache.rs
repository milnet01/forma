//! Tom Forsyth (2006) *Linear-Speed Vertex Cache Optimisation* + Vertex Fetch Reordering
//! + Post-Transform FIFO/LRU Cache Analyzer (ACMR / ATVR).
//!
//! References:
//! - Tom Forsyth, *Linear-Speed Vertex Cache Optimisation*, 2006 (cache size 32,
//!   `CacheDecayPower = 1.5`, `LastTriScore = 0.75`, `ValenceBoostScale = 2.0`,
//!   `ValenceBoostPower = 0.5`).
//! - Arseny Kapoulkine (`zeux/meshoptimizer`): compute normals/tangents BEFORE reordering
//!   indices and vertices.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const MAX_VERTEX_CACHE_SIZE: usize = 32;
const CACHE_DECAY_POWER: f32 = 1.5;
const LAST_TRI_SCORE: f32 = 0.75;
const VALENCE_BOOST_SCALE: f32 = 2.0;
const VALENCE_BOOST_POWER: f32 = 0.5;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct VertexCacheStats {
    pub triangle_count: usize,
    pub vertex_count: usize,
    pub cache_size: usize,
    pub cache_misses: usize,
    /// Average Cache Miss Ratio (`cache_misses / triangle_count`, ideal ~0.5–0.75 on closed meshes).
    pub acmr: f64,
    /// Average Transform to Vertex Ratio (`cache_misses / unique_referenced_vertices`, ideal ~1.0).
    pub atvr: f64,
}

/// Simulate a post-transform FIFO vertex cache of size `cache_size` (default 16 or 32)
/// and return ACMR / ATVR metrics.
#[must_use]
pub fn analyze_vertex_cache(
    indices: &[u32],
    vertex_count: usize,
    cache_size: usize,
) -> VertexCacheStats {
    let tri_count = indices.len() / 3;
    let cap = cache_size.max(3);
    if tri_count == 0 {
        return VertexCacheStats {
            triangle_count: 0,
            vertex_count,
            cache_size: cap,
            cache_misses: 0,
            acmr: 0.0,
            atvr: 0.0,
        };
    }

    let mut fifo: VecDeque<u32> = VecDeque::with_capacity(cap);
    let mut used = vec![false; vertex_count.max(1)];
    let mut unique_used = 0usize;
    let mut misses = 0usize;

    for &idx in &indices[..tri_count * 3] {
        let ui = idx as usize;
        if ui < used.len() && !used[ui] {
            used[ui] = true;
            unique_used += 1;
        }
        if !fifo.contains(&idx) {
            misses += 1;
            if fifo.len() >= cap {
                fifo.pop_front();
            }
            fifo.push_back(idx);
        }
    }

    let acmr = misses as f64 / tri_count as f64;
    let atvr = if unique_used > 0 {
        misses as f64 / unique_used as f64
    } else {
        0.0
    };

    VertexCacheStats {
        triangle_count: tri_count,
        vertex_count,
        cache_size: cap,
        cache_misses: misses,
        acmr,
        atvr,
    }
}

#[inline]
fn find_vertex_score(cache_pos: i32, active_tris: u32) -> f32 {
    if active_tris == 0 {
        return -1.0;
    }
    let mut score = if cache_pos < 0 {
        0.0
    } else if cache_pos < 3 {
        LAST_TRI_SCORE
    } else {
        let scaler = 1.0 / (MAX_VERTEX_CACHE_SIZE - 3) as f32;
        let s = 1.0 - (cache_pos - 3) as f32 * scaler;
        s.max(0.0).powf(CACHE_DECAY_POWER)
    };
    let valence_boost = (active_tris as f32).powf(-VALENCE_BOOST_POWER);
    score += VALENCE_BOOST_SCALE * valence_boost;
    score
}

/// Reorder triangle indices using Tom Forsyth's (2006) linear-speed post-transform vertex cache
/// optimization algorithm. Returns a new index buffer of identical length containing the exact
/// same triangle set in cache-friendly draw order.
#[must_use]
pub fn optimize_vertex_cache(indices: &[u32], vertex_count: usize) -> Vec<u32> {
    let tri_count = indices.len() / 3;
    if tri_count <= 1 || vertex_count == 0 {
        return indices.to_vec();
    }

    let mut vert_valence = vec![0_u32; vertex_count];
    for &idx in &indices[..tri_count * 3] {
        let ui = idx as usize;
        if ui < vertex_count {
            vert_valence[ui] += 1;
        }
    }

    // Build flat adjacency list: vertex -> incident triangles
    let mut vert_offsets = vec![0_usize; vertex_count + 1];
    for v in 0..vertex_count {
        vert_offsets[v + 1] = vert_offsets[v] + vert_valence[v] as usize;
    }
    let mut adj_tris = vec![0_usize; vert_offsets[vertex_count]];
    let mut cursor = vert_offsets[..vertex_count].to_vec();
    for t in 0..tri_count {
        for k in 0..3 {
            let v = indices[t * 3 + k] as usize;
            if v < vertex_count {
                adj_tris[cursor[v]] = t;
                cursor[v] += 1;
            }
        }
    }

    let mut cache_pos = vec![-1_i32; vertex_count];
    let mut active_tris = vert_valence;
    let mut vert_score = vec![0.0_f32; vertex_count];
    for v in 0..vertex_count {
        vert_score[v] = find_vertex_score(-1, active_tris[v]);
    }

    let mut tri_added = vec![false; tri_count];
    let mut tri_score = vec![0.0_f32; tri_count];
    for t in 0..tri_count {
        let mut s = 0.0_f32;
        for k in 0..3 {
            let v = indices[t * 3 + k] as usize;
            if v < vertex_count {
                s += vert_score[v];
            }
        }
        tri_score[t] = s;
    }

    let mut cache: Vec<usize> = Vec::with_capacity(MAX_VERTEX_CACHE_SIZE + 3);
    let mut out = Vec::with_capacity(tri_count * 3);
    let mut scan_cursor = 0usize;
    let mut best_tri: Option<usize> = None;

    for _ in 0..tri_count {
        // If no cached candidate, scan linearly for the highest-scoring remaining triangle
        let chosen = match best_tri {
            Some(t) if !tri_added[t] => t,
            _ => {
                let mut pick = None;
                let mut pick_score = f32::NEG_INFINITY;
                // Advance scan_cursor past already-emitted triangles for O(N) total scan
                while scan_cursor < tri_count && tri_added[scan_cursor] {
                    scan_cursor += 1;
                }
                for t in scan_cursor..tri_count {
                    if !tri_added[t] && tri_score[t] > pick_score {
                        pick_score = tri_score[t];
                        pick = Some(t);
                        // Early exit when we find a strong candidate
                        if pick_score >= VALENCE_BOOST_SCALE * 2.5 {
                            break;
                        }
                    }
                }
                match pick {
                    Some(t) => t,
                    None => break,
                }
            }
        };

        tri_added[chosen] = true;
        let tv = [
            indices[chosen * 3] as usize,
            indices[chosen * 3 + 1] as usize,
            indices[chosen * 3 + 2] as usize,
        ];
        out.push(tv[0] as u32);
        out.push(tv[1] as u32);
        out.push(tv[2] as u32);

        // Decrement active valence and move triangle vertices to the front of the LRU cache
        for &v in &tv {
            if v >= vertex_count {
                continue;
            }
            active_tris[v] = active_tris[v].saturating_sub(1);
            if let Some(pos) = cache.iter().position(|&c| c == v) {
                cache.remove(pos);
            }
            cache.insert(0, v);
        }

        // Collect all vertices in the updated cache (including up to 3 evicted tail entries)
        let mut evicted: [Option<usize>; 3] = [None; 3];
        let mut evict_count = 0usize;
        while cache.len() > MAX_VERTEX_CACHE_SIZE {
            if let Some(ev) = cache.pop() {
                cache_pos[ev] = -1;
                if evict_count < 3 {
                    evicted[evict_count] = Some(ev);
                    evict_count += 1;
                }
            }
        }
        for (pos, &v) in cache.iter().enumerate() {
            cache_pos[v] = pos as i32;
        }

        // Recompute scores for cached + evicted vertices and track best adjacent triangle
        let mut next_best: Option<usize> = None;
        let mut next_best_score = f32::NEG_INFINITY;

        let affected = cache
            .iter()
            .copied()
            .chain(evicted.into_iter().flatten());
        for v in affected {
            let old_s = vert_score[v];
            let new_s = find_vertex_score(cache_pos[v], active_tris[v]);
            let delta = new_s - old_s;
            vert_score[v] = new_s;

            let start = vert_offsets[v];
            let end = vert_offsets[v + 1];
            for &t in &adj_tris[start..end] {
                if !tri_added[t] {
                    tri_score[t] += delta;
                    if tri_score[t] > next_best_score {
                        next_best_score = tri_score[t];
                        next_best = Some(t);
                    }
                }
            }
        }
        best_tri = next_best;
    }

    out
}

/// Build a vertex fetch remap table (`old_index -> Option<new_index>`) ordering vertices in exact
/// first-use order from `indices`, maximizing pre-transform GPU memory prefetch locality.
#[must_use]
pub fn build_vertex_fetch_remap(indices: &[u32], vertex_count: usize) -> (Vec<u32>, Vec<usize>) {
    let mut old_to_new: Vec<Option<u32>> = vec![None; vertex_count];
    let mut new_to_old: Vec<usize> = Vec::with_capacity(vertex_count);
    let mut remapped_indices = Vec::with_capacity(indices.len());

    for &idx in indices {
        let old = idx as usize;
        if old >= vertex_count {
            continue;
        }
        let new_idx = match old_to_new[old] {
            Some(ni) => ni,
            None => {
                let ni = new_to_old.len() as u32;
                old_to_new[old] = Some(ni);
                new_to_old.push(old);
                ni
            }
        };
        remapped_indices.push(new_idx);
    }

    (remapped_indices, new_to_old)
}
