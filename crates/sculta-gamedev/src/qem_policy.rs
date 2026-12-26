//! Compiled-in `int8`-quantized micro-MLP for feature-preserving Garland-Heckbert QEM
//! edge-collapse decimation (`14 -> 24 -> 12 -> 1`, `796 B` `int8`), ported from
//! `wrong-nebula/hullyeah` (MIT/Apache-2.0).
//!
//! Uses 14 live zero-allocation 1-ring geometric descriptors (dihedral, curvature spread,
//! post-collapse normal tilt, signed tetrahedral volume drift, triangle sliver quality,
//! area footprint) trained against a multi-stage BVH Hausdorff + volume-drift oracle
//! (-15.4% max Hausdorff spike, -26.2% volume drift on held-out Sculta LODs).

use sculta_core::math::Vec3;

pub const QEM_FEATURES: usize = 14;

/// Active triangle-mesh state needed to evaluate a live 1-ring QEM collapse candidate.
pub struct QemMeshState<'a> {
    pub verts: &'a [Vec3],
    pub tris: &'a [[usize; 3]],
    pub tri_alive: &'a [bool],
    pub vert_tris: &'a [Vec<usize>],
    pub diag: f64,
}

/// Extract 14 live, zero-allocation, scale-invariant geometric features for candidate edge
/// collapse `(u, v) -> pos` directly from the active 1-ring triangles of `u` and `v`.
///
/// Returns `None` if the collapse has no valid surviving 1-ring or folds a triangle.
#[inline]
#[must_use]
pub fn extract_live_qem_features(
    state: &QemMeshState<'_>,
    edge: (usize, usize),
    pos: Vec3,
    raw_qem_cost: f64,
    is_boundary: bool,
) -> Option<[f64; QEM_FEATURES]> {
    let (u, v) = edge;
    let pu = state.verts[u];
    let pv = state.verts[v];
    let e_len = (pv - pu).len().max(1e-9);
    let mid = (pu + pv) * 0.5;
    let diag = state.diag.max(1e-5);
    let diag3 = diag * diag * diag;

    let mut shared_norms = [Vec3::ZERO; 2];
    let mut shared_cnt = 0usize;
    let mut shared_area = 0.0_f64;
    let mut shared_n_sum = Vec3::ZERO;
    let mut shared_vol_before = 0.0_f64;

    let mut old_ring_area = 0.0_f64;
    let mut new_ring_area = 0.0_f64;
    let mut n_sum = Vec3::ZERO;
    let mut n_area_sum = 0.0_f64;
    let mut vol_before = 0.0_f64;
    let mut vol_after = 0.0_f64;
    let mut max_tilt = 0.0_f64;
    let mut tilt_area_sum = 0.0_f64;
    let mut min_q_new = 1.0_f64;
    let mut min_q_ratio = 1.0_f64;
    let mut ring_cnt = 0usize;

    let sqrt3_4 = 6.928_203_230_275_509_f64; // 4 * sqrt(3)

    let mut process_ring_tri = |t: [usize; 3]| -> bool {
        let oa = state.verts[t[0]];
        let ob = state.verts[t[1]];
        let oc = state.verts[t[2]];
        let old_cr = (ob - oa).cross(oc - oa);
        let old_len = old_cr.len();
        let old_a = 0.5 * old_len;
        let old_n = if old_len > 1e-14 {
            old_cr / old_len
        } else {
            Vec3::ZERO
        };

        vol_before += (oa - mid).dot((ob - mid).cross(oc - mid)) / 6.0;
        n_sum += old_n * old_a;
        n_area_sum += old_a;
        old_ring_area += old_a;

        let p0 = if t[0] == u || t[0] == v { pos } else { oa };
        let p1 = if t[1] == u || t[1] == v { pos } else { ob };
        let p2 = if t[2] == u || t[2] == v { pos } else { oc };

        vol_after += (p0 - mid).dot((p1 - mid).cross(p2 - mid)) / 6.0;

        let new_cr = (p1 - p0).cross(p2 - p0);
        let new_len = new_cr.len();
        if new_len < 2e-9 {
            return false;
        }
        let new_a = 0.5 * new_len;
        let new_n = new_cr / new_len;
        let dot = new_n.dot(old_n).clamp(-1.0, 1.0);
        if dot < 0.2 {
            return false;
        }

        let tilt = (1.0 - dot).max(0.0);
        if tilt > max_tilt {
            max_tilt = tilt;
        }
        tilt_area_sum += tilt * new_a;
        new_ring_area += new_a;

        let l2_old = (ob - oa).len_sq() + (oc - ob).len_sq() + (oa - oc).len_sq();
        let l2_new = (p1 - p0).len_sq() + (p2 - p1).len_sq() + (p0 - p2).len_sq();
        let q_old = if l2_old > 1e-16 {
            (sqrt3_4 * old_a / l2_old).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q_new = if l2_new > 1e-16 {
            (sqrt3_4 * new_a / l2_new).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if q_new < min_q_new {
            min_q_new = q_new;
        }
        if q_old > 1e-4 {
            let r = (q_new / q_old).clamp(0.0, 1.0);
            if r < min_q_ratio {
                min_q_ratio = r;
            }
        }
        ring_cnt += 1;
        true
    };

    for &ti in &state.vert_tris[u] {
        if !state.tri_alive[ti] {
            continue;
        }
        let t = state.tris[ti];
        let has_v = t[0] == v || t[1] == v || t[2] == v;
        if has_v {
            let oa = state.verts[t[0]];
            let ob = state.verts[t[1]];
            let oc = state.verts[t[2]];
            let cr = (ob - oa).cross(oc - oa);
            let len = cr.len();
            let a = 0.5 * len;
            let n = if len > 1e-14 { cr / len } else { Vec3::ZERO };
            if shared_cnt < 2 {
                shared_norms[shared_cnt] = n;
            }
            shared_cnt += 1;
            shared_area += a;
            shared_n_sum += n * a;
            shared_vol_before += (oa - mid).dot((ob - mid).cross(oc - mid)) / 6.0;
        } else if !process_ring_tri(t) {
            return None;
        }
    }

    for &ti in &state.vert_tris[v] {
        if !state.tri_alive[ti] {
            continue;
        }
        let t = state.tris[ti];
        if t[0] == u || t[1] == u || t[2] == u {
            continue;
        }
        if !process_ring_tri(t) {
            return None;
        }
    }
    // Release closure borrows cleanly before reading accumulated ring sums
    let _ = process_ring_tri;
    n_sum += shared_n_sum;
    n_area_sum += shared_area;
    vol_before += shared_vol_before;

    if ring_cnt == 0 {
        return None;
    }

    let edge_dihed = if shared_cnt == 2 {
        shared_norms[0].dot(shared_norms[1]).clamp(-1.0, 1.0).acos()
    } else {
        std::f64::consts::FRAC_PI_2
    };

    let norm_cost = (raw_qem_cost / (diag * diag * 1e-6)).max(0.0).ln_1p() / 12.0;
    let total_old_area = (old_ring_area + shared_area).max(1e-12);
    let ring_area_sqrt = (total_old_area.sqrt() / diag * 2.5).clamp(0.0, 1.0);
    let norm_spread = if n_area_sum > 1e-12 {
        (1.0 - n_sum.len() / n_area_sum).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mean_tilt = (tilt_area_sum / new_ring_area.max(1e-12)).clamp(0.0, 1.0);
    let vol_drift = (((vol_after - vol_before).abs() / diag3) * 1e4).ln_1p() / 8.0;
    let area_change = ((new_ring_area - old_ring_area).abs() / total_old_area).clamp(0.0, 1.0);
    let opt_jump = ((pos - mid).len() / e_len * 0.5).clamp(0.0, 1.0);

    Some([
        norm_cost.clamp(0.0, 1.0),
        (e_len / diag * 4.0).clamp(0.0, 1.0),
        ring_area_sqrt,
        (edge_dihed / std::f64::consts::PI).clamp(0.0, 1.0),
        if edge_dihed > std::f64::consts::FRAC_PI_6 {
            1.0
        } else {
            0.0
        },
        norm_spread,
        max_tilt.clamp(0.0, 1.0),
        mean_tilt,
        vol_drift.clamp(0.0, 1.0),
        (1.0 - min_q_new).clamp(0.0, 1.0),
        (1.0 - min_q_ratio).clamp(0.0, 1.0),
        area_change,
        opt_jump,
        if is_boundary { 1.0 } else { 0.0 },
    ])
}

// Compiled-in `int8` QEM Feature-Preservation MLP (796 B) from Hullyeah:
// Trained on 224 disjoint Sculta meshes (52,689 multi-stage edges).
// Val Pearson r = 0.9351 · Stage Spearman rho = 0.8887 (vs vanilla QEM 0.7867).

const QW1: [i8; 336] = [
    2, 4, 7, 11, 4, 6, -4, -9, -11, 0, -5, -18, 2, 1, -2, -1,
    4, 4, -5, 3, -3, -9, 3, 5, -4, 3, 2, -4, -3, -3, 10, -6,
    4, 2, -5, -9, 6, 7, 1, 1, 10, -2, -1, 7, -2, 1, 6, -5,
    5, -10, -3, -1, -11, 20, 6, 3, 7, 2, 3, -4, 4, -3, 7, 11,
    -3, 1, 6, -3, -6, -4, 1, -1, -5, -32, -9, 5, 3, -22, -68, -2,
    1, -8, -8, -2, -3, 6, 7, -16, 0, 7, 5, 2, -26, -4, -2, -5,
    18, -2, -2, -6, -3, 2, -1, -4, 0, -4, -5, -3, -5, -4, 6, 1,
    2, -6, -4, -2, 1, -5, -3, -4, 0, -2, 0, -4, -4, -4, 0, -4,
    -1, -2, 7, 3, 0, -16, 37, 1, 1, 10, -1, -1, 8, -5, 0, -2,
    5, 4, 6, 16, -2, -3, 3, 1, -7, -5, 8, 7, -17, -2, 2, 7,
    3, -3, -34, 1, -5, -13, -1, 5, -19, 1, 8, 6, 1, 8, 2, -127,
    -42, -4, 2, 0, 14, 3, -12, -12, 10, 4, 3, 1, -56, -65, 2, 1,
    1, 11, -4, -1, 4, 4, -2, 8, -6, -2, 3, -56, -25, -3, -2, -18,
    5, 2, 10, 5, -13, -4, 0, 8, 7, 14, 3, 0, -1, 7, -11, -1,
    -2, -3, -9, 9, -3, -6, -5, -6, -2, 4, 0, 14, -3, -5, 3, -5,
    -1, -12, -1, -4, 1, -48, -4, 2, 0, 15, 7, -4, -1, -3, -2, -6,
    3, -4, 3, 3, 4, -5, 4, -3, 2, 6, -2, -1, -2, -6, 2, -7,
    3, 4, 5, -2, -6, 0, 3, -6, 3, -2, -9, 5, -1, -6, -7, -15,
    -19, -4, 1, 18, 9, -6, 7, 0, -2, 2, 1, 2, 3, 7, -3, 2,
    -3, 3, -1, 2, -4, 0, 2, 5, -6, 3, 2, -9, 6, 9, 2, 12,
    1, -1, 11, 6, -5, -2, -2, -7, 2, 12, -1, 3, -4, -7, -1, -5,
];
const QS1: f32 = 3.455_482e-4;
const QB1: [f32; 24] = [
    0.018664, 0.219092, -0.033338, 0.133090, 0.027597, 0.351471, 0.087935, -0.237981,
    -0.215816, -0.241531, 0.264894, 0.143855, -0.045347, -0.055100, 0.118093, 0.191251,
    0.562614, 0.300926, -0.264670, -0.014133, 0.207722, -0.010863, 0.119023, 0.321478,
];

const QW2: [i8; 288] = [
    3, -5, -15, -2, 14, -31, -38, -9, -11, -18, 18, 38, -119, -23, 68, 9,
    4, 35, 10, -9, 40, 0, 0, 18, 0, 11, -10, -4, 7, -3, -2, -5,
    8, 6, 4, -6, -9, 1, 3, -5, -3, 8, 1, 1, -3, -10, -11, -6,
    0, 1, -11, -11, 19, -29, -30, -6, -5, -15, -1, 24, -117, -27, 68, 21,
    8, 31, -2, -8, 28, 11, -2, 6, -27, 13, -5, 23, -5, 44, 28, 1,
    -3, 43, 6, -22, 35, 16, -93, 2, 29, -31, -1, -14, -27, 3, 14, -2,
    -21, 25, -4, 7, -12, 43, 21, -8, 4, 9, -13, -121, 42, 34, -50, -12,
    18, -31, -6, 4, -62, -6, 13, 7, 17, -6, -8, -1, 3, -48, -32, -2,
    11, -13, 11, 32, -107, -36, 78, 14, 3, 39, -3, -6, 28, 1, -1, 18,
    6, 3, -11, -9, -6, -4, -2, -11, 4, -11, -9, -11, 12, -13, 7, -2,
    -3, 6, -1, 6, 6, -13, 2, 0, 16, 0, -1, -12, 10, -28, -32, 0,
    -11, -24, 1, 40, -127, -35, 78, 18, 6, 30, 7, 11, 38, 6, -8, 17,
    -23, 14, 1, 10, 4, 46, 35, 11, 8, 45, 8, -37, 17, 19, -97, -11,
    11, -33, -7, -11, -22, 7, 21, -6, -3, 5, -7, -7, 5, -11, 0, 10,
    2, 2, -8, -1, 1, 3, 4, 8, -10, -1, -6, -9, -2, -12, 7, -1,
    -5, 5, -12, -6, -4, -9, -8, -2, 9, 9, 6, -5, -7, 9, 4, 1,
    0, -10, -4, 10, -2, -1, -11, -5, -27, -3, -7, 30, -19, 48, -1, -6,
    4, 33, -3, -62, 19, 18, -105, -13, 23, -23, 10, 5, -29, -2, 12, 0,
];
const QS2: f32 = 5.520_306e-4;
const QB2: [f32; 12] = [
    0.053124, -0.092066, 0.218031, 0.098574, 0.330817, 0.100888, 0.006580, 0.246359,
    0.242649, -0.142418, -0.059558, 0.336424,
];

const QW3: [i8; 12] = [-85, 8, -85, 97, 127, -62, 11, -52, 91, -27, -2, 102];
const QS3: f32 = 2.434_255_6e-4;
const QB3: f32 = 0.360468;

/// Predict positive feature-preservation cost multiplier `exp(log_delta)` for QEM edge `(u, v)`.
#[inline]
#[must_use]
pub fn score_qem_multiplier(feat: &[f64; QEM_FEATURES]) -> f64 {
    let mut xq = [0_i32; QEM_FEATURES];
    for (dst, &val) in xq.iter_mut().zip(feat.iter()) {
        *dst = (val * 127.0).round().clamp(-127.0, 127.0) as i32;
    }
    let mut h1q = [0_i32; 24];
    for (o, h1) in h1q.iter_mut().enumerate() {
        let row = &QW1[o * 14..(o + 1) * 14];
        let acc: i32 = xq
            .iter()
            .zip(row.iter())
            .map(|(&x, &w)| x * i32::from(w))
            .sum();
        let v = (acc as f32) * QS1 + QB1[o];
        if v > 0.0 {
            *h1 = (v * 32.0).round().clamp(0.0, 127.0) as i32;
        }
    }
    let mut h2q = [0_i32; 12];
    for (o, h2) in h2q.iter_mut().enumerate() {
        let row = &QW2[o * 24..(o + 1) * 24];
        let acc: i32 = h1q
            .iter()
            .zip(row.iter())
            .map(|(&x, &w)| x * i32::from(w))
            .sum();
        let v = (acc as f32) * QS2 + QB2[o];
        if v > 0.0 {
            *h2 = (v * 32.0).round().clamp(0.0, 127.0) as i32;
        }
    }
    let acc: i32 = h2q
        .iter()
        .zip(QW3.iter())
        .map(|(&x, &w)| x * i32::from(w))
        .sum();
    let log_delta = (f64::from((acc as f32) * QS3 + QB3) * 0.60).clamp(-1.5, 2.0);
    log_delta.exp()
}
