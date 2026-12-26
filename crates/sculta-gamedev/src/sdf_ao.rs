//! Pure-Rust CPU port of **`Fast-SDF-AO`** (`wrong-nebula/Fast-SDF-AO`) + Hullyeah's compiled-in
//! `int8` Multi-Cone SDF-AO Calibrator (`844 B`, `16 -> 24 -> 12 -> 1`, zero `unsafe`, zero deps).
//!
//! Computes exact 3D Euclidean Distance Transform (`SdfGrid`, Felzenszwalb & Huttenlocher 2012)
//! in `O(N^3)` and evaluates noise-free, rotation-invariant 13-tap hemisphere SDF cone AO
//! calibrated directly against 64-spp cosine-weighted Monte Carlo ground truth (`MAE = 0.0431`,
//! `Pearson r = 0.914`, zero grain).

use sculta_core::math::Vec3;
use sculta_core::PolyMesh;

pub const AO_FEATURES: usize = 16;

/// Compact 3D isotropic Euclidean Unsigned Distance Field built in `O(N^3)` via exact separable EDT.
pub struct SdfGrid {
    nx: usize,
    ny: usize,
    nz: usize,
    pub voxel: f64,
    min_f: [f32; 3],
    voxel_f: f32,
    inv_voxel_f: f32,
    data: Vec<f32>,
}

impl SdfGrid {
    /// Build a 3D Euclidean unsigned distance field around `mesh` at `target_dim` (`24..=64`).
    #[must_use]
    pub fn build(mesh: &PolyMesh, target_dim: usize) -> Self {
        let bb = mesh.aabb();
        let sz = bb.size();
        let max_axis = sz.x.max(sz.y).max(sz.z).max(1e-4);
        let pad = max_axis * 0.12;
        let min = bb.min - Vec3::new(pad, pad, pad);
        let span = sz + Vec3::new(2.0 * pad, 2.0 * pad, 2.0 * pad);
        let max_span = span.x.max(span.y).max(span.z).max(1e-4);

        let dim = target_dim.clamp(24, 64);
        let voxel = max_span / (dim - 1) as f64;
        let inv_voxel = 1.0 / voxel;
        let nx = ((span.x * inv_voxel).ceil() as usize + 1).clamp(8, dim + 2);
        let ny = ((span.y * inv_voxel).ceil() as usize + 1).clamp(8, dim + 2);
        let nz = ((span.z * inv_voxel).ceil() as usize + 1).clamp(8, dim + 2);

        const INF: f32 = 1e18;
        let mut d2 = vec![INF; nx * ny * nz];

        // Sub-voxel surface rasterization across every triangulated face
        let step = voxel * 0.45;
        for (fi, f) in mesh.faces.iter().enumerate() {
            for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
                let a = mesh.verts[f.verts[c0]];
                let b = mesh.verts[f.verts[c1]];
                let c = mesh.verts[f.verts[c2]];
                let max_e = (b - a)
                    .len_sq()
                    .max((c - a).len_sq())
                    .max((c - b).len_sq())
                    .sqrt();
                let n_sub = ((max_e / step).ceil() as usize).clamp(1, 24);
                let inv_n = 1.0 / n_sub as f64;

                for i in 0..=n_sub {
                    let u = i as f64 * inv_n;
                    for j in 0..=(n_sub - i) {
                        let v = j as f64 * inv_n;
                        let w = 1.0 - u - v;
                        let p = a * w + b * u + c * v;
                        let fx = (p.x - min.x) * inv_voxel;
                        let fy = (p.y - min.y) * inv_voxel;
                        let fz = (p.z - min.z) * inv_voxel;
                        let ix = (fx.round() as isize).clamp(0, (nx - 1) as isize) as usize;
                        let iy = (fy.round() as isize).clamp(0, (ny - 1) as isize) as usize;
                        let iz = (fz.round() as isize).clamp(0, (nz - 1) as isize) as usize;
                        let dx = (ix as f64 - fx) as f32;
                        let dy = (iy as f64 - fy) as f32;
                        let dz = (iz as f64 - fz) as f32;
                        let local_d2 = dx * dx + dy * dy + dz * dz;
                        let idx = (iz * ny + iy) * nx + ix;
                        if local_d2 < d2[idx] {
                            d2[idx] = local_d2;
                        }
                    }
                }
            }
        }

        // Separable Felzenszwalb-Huttenlocher EDT: X + Y passes fused per Z-slice
        let slice_sz = nx * ny;
        let max_xy = nx.max(ny);
        let mut f_buf = vec![0.0_f32; max_xy.max(nz)];
        let mut out_buf = vec![0.0_f32; max_xy.max(nz)];
        let mut v_idx = vec![0_usize; max_xy.max(nz)];
        let mut z_dom = vec![0.0_f32; max_xy.max(nz) + 1];

        for slice in d2.chunks_exact_mut(slice_sz) {
            for y in 0..ny {
                let row = y * nx;
                f_buf[..nx].copy_from_slice(&slice[row..row + nx]);
                edt_1d(&f_buf[..nx], &mut out_buf[..nx], &mut v_idx, &mut z_dom);
                slice[row..row + nx].copy_from_slice(&out_buf[..nx]);
            }
            for x in 0..nx {
                for y in 0..ny {
                    f_buf[y] = slice[y * nx + x];
                }
                edt_1d(&f_buf[..ny], &mut out_buf[..ny], &mut v_idx, &mut z_dom);
                for y in 0..ny {
                    slice[y * nx + x] = out_buf[y];
                }
            }
        }

        // Z pass
        for y in 0..ny {
            for x in 0..nx {
                for z in 0..nz {
                    f_buf[z] = d2[(z * ny + y) * nx + x];
                }
                edt_1d(&f_buf[..nz], &mut out_buf[..nz], &mut v_idx, &mut z_dom);
                for z in 0..nz {
                    d2[(z * ny + y) * nx + x] = out_buf[z];
                }
            }
        }

        let v_f32 = voxel as f32;
        for val in &mut d2 {
            *val = val.max(0.0).sqrt() * v_f32;
        }

        Self {
            nx,
            ny,
            nz,
            voxel,
            min_f: [min.x as f32, min.y as f32, min.z as f32],
            voxel_f: v_f32,
            inv_voxel_f: inv_voxel as f32,
            data: d2,
        }
    }

    /// Fast `f32`-native trilinear SDF lookup with exact 1-Lipschitz exterior distance clamping.
    #[inline]
    #[must_use]
    pub fn sample_f32(&self, px: f32, py: f32, pz: f32) -> f32 {
        let gx = (px - self.min_f[0]) * self.inv_voxel_f;
        let gy = (py - self.min_f[1]) * self.inv_voxel_f;
        let gz = (pz - self.min_f[2]) * self.inv_voxel_f;

        let mx = (self.nx - 1) as f32;
        let my = (self.ny - 1) as f32;
        let mz = (self.nz - 1) as f32;

        let cx = gx.clamp(0.0, mx);
        let cy = gy.clamp(0.0, my);
        let cz = gz.clamp(0.0, mz);

        let extra = if (gx - cx).abs() > 0.0 || (gy - cy).abs() > 0.0 || (gz - cz).abs() > 0.0 {
            let dx = (gx - cx) * self.voxel_f;
            let dy = (gy - cy) * self.voxel_f;
            let dz = (gz - cz) * self.voxel_f;
            (dx * dx + dy * dy + dz * dz).sqrt()
        } else {
            0.0
        };

        let x0 = (cx as usize).min(self.nx - 2);
        let y0 = (cy as usize).min(self.ny - 2);
        let z0 = (cz as usize).min(self.nz - 2);
        let tx = cx - x0 as f32;
        let ty = cy - y0 as f32;
        let tz = cz - z0 as f32;

        let nx = self.nx;
        let slice = nx * self.ny;
        let o000 = z0 * slice + y0 * nx + x0;
        let o010 = o000 + nx;
        let o001 = o000 + slice;
        let o011 = o010 + slice;
        let d = &self.data[..=o011 + 1];

        let c00 = d[o000] + (d[o000 + 1] - d[o000]) * tx;
        let c10 = d[o010] + (d[o010 + 1] - d[o010]) * tx;
        let c01 = d[o001] + (d[o001 + 1] - d[o001]) * tx;
        let c11 = d[o011] + (d[o011 + 1] - d[o011]) * tx;
        let c0 = c00 + (c10 - c00) * ty;
        let c1 = c01 + (c11 - c01) * ty;
        (c0 + (c1 - c0) * tz) + extra
    }
}

/// Exact 1D squared Euclidean Distance Transform (Felzenszwalb & Huttenlocher 2012).
fn edt_1d(f: &[f32], out: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;

    for (q, &fq) in f.iter().enumerate().skip(1) {
        if fq >= 1e17 {
            continue;
        }
        loop {
            let vk = v[k];
            let fvk = f[vk];
            let s = if fvk >= 1e17 {
                f32::NEG_INFINITY
            } else {
                ((fq + (q * q) as f32) - (fvk + (vk * vk) as f32))
                    / (2.0 * (q as f32 - vk as f32))
            };
            if s <= z[k] {
                if k == 0 {
                    v[0] = q;
                    z[0] = f32::NEG_INFINITY;
                    z[1] = f32::INFINITY;
                    break;
                }
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
    }

    let mut ki = 0usize;
    for (q, dst) in out.iter_mut().enumerate().take(n) {
        let qf = q as f32;
        while z[ki + 1] < qf {
            ki += 1;
        }
        let dq = qf - v[ki] as f32;
        *dst = dq * dq + f[v[ki]];
    }
}

#[inline]
fn sort4_f32(mut v: [f32; 4]) -> [f32; 4] {
    if v[0] > v[1] {
        v.swap(0, 1);
    }
    if v[2] > v[3] {
        v.swap(2, 3);
    }
    if v[0] > v[2] {
        v.swap(0, 2);
    }
    if v[1] > v[3] {
        v.swap(1, 3);
    }
    if v[1] > v[2] {
        v.swap(1, 2);
    }
    v
}

// Compiled-in `int8` Multi-Cone SDF-AO Calibrator (844 B) from Hullyeah / Fast-SDF-AO:
// Trained on 606 disjoint Sculta meshes (416,091 64-spp surface samples).
// Val MAE = 0.0431 · Pearson r = 0.9140.

const AW1: [i8; 384] = [
    47, 17, -7, 11, -10, 11, 17, 38, 33, -22, 22, 7, 21, -1, 13, 19,
    18, 26, -5, 11, 6, 3, -1, -36, -18, -2, -7, -31, 19, 30, 17, -30,
    6, -4, -12, 3, -5, 6, -5, -12, -3, -12, 0, 8, 2, -14, 2, -4,
    6, -13, -19, -9, -15, 11, 2, 4, 4, -3, 10, -14, -2, -14, 3, -7,
    -40, -30, -36, 10, -1, -42, -14, 8, 41, 18, 21, 18, -20, 33, -12, 6,
    -9, -11, 9, -7, 10, -4, 9, -13, -8, 5, 4, -4, 10, 11, -12, -9,
    -6, -30, -3, -27, -29, -15, -10, 64, -46, -41, -8, 30, -11, -2, 35, 17,
    5, -15, -11, -6, 3, -15, -7, -10, 0, -6, -1, -11, -11, -10, -6, -13,
    29, 9, 24, 17, -4, 18, 18, 3, -3, -28, 9, -2, 6, -2, 13, 22,
    -4, 33, 36, 42, 35, -4, 16, -53, -2, -24, 20, -18, 20, 51, 0, 1,
    28, 39, 5, -54, 5, 34, 17, 48, 23, -56, -21, -55, 26, -45, 3, 22,
    -14, 4, 11, -17, 2, 7, 1, -8, 7, 7, 4, -5, -6, 1, -5, -6,
    35, 23, 10, 3, 21, 15, 31, 28, 13, -4, 17, 12, -1, -9, -4, 11,
    -8, 3, 8, 5, -17, -13, -5, 13, 0, -7, 4, -9, -14, 9, -10, -6,
    10, 24, 19, 11, -2, -1, 10, 29, 18, 9, 9, 2, 7, -13, -13, 8,
    7, -8, -3, -10, -3, -12, -11, 5, -5, 10, -5, -12, -3, -8, -5, -16,
    6, 30, 43, 31, 56, 7, 29, -64, -4, 10, 3, -8, 4, 65, 8, -7,
    54, 58, 10, 6, -42, 2, 41, -57, -20, -80, 11, -52, 47, 70, -14, 55,
    7, -39, -20, -50, -64, -36, -17, 89, -50, -28, 4, 22, 19, -18, 13, -11,
    25, 19, -16, -9, -20, 13, 38, 38, 4, 7, 20, 2, 23, 5, 3, 24,
    -13, -4, 11, 7, -11, -14, -12, -18, -13, -5, 10, 1, -14, -14, 6, -13,
    -2, 8, -8, -2, -1, -4, -8, -15, -13, -9, 16, -8, -11, 4, 5, 9,
    76, 77, -53, -16, 2, 8, 17, -66, 35, -37, -8, -89, 62, 127, 32, 38,
    4, 3, 34, 43, -67, -4, 24, -22, 40, 44, -1, -50, 4, -5, 29, 12,
];
const AS1: f32 = 1.186_627_7e-4;
const AB1: [f32; 24] = [
    -0.163126, 0.208412, -0.319526, -0.134209, 0.806114, -0.054379, 1.079509, -0.104035,
    0.128291, 0.027396, -0.257967, -0.169738, -0.377689, -0.020150, -0.087977, -0.115245,
    -0.038497, 0.314177, 1.270194, -0.255379, -0.090684, -0.226036, -0.283534, -0.541128,
];
const AA1: f32 = 45.386_116;

const AW2: [i8; 288] = [
    -13, 9, -3, -4, 33, 2, 5, -3, -3, 18, 21, -4, -18, -3, -7, 4,
    17, 8, -6, -16, -1, 2, 3, -13, 1, 10, -2, 5, -80, 0, -63, 1,
    0, 18, -10, 5, 14, -2, 0, 5, 33, -5, -124, -6, -6, 1, 17, 25,
    -5, 11, 0, -4, -127, 1, -6, -4, 0, 6, -6, -3, 8, 3, 2, 4,
    17, 10, -23, 2, -3, -4, 14, -4, 10, 0, -1, 2, -2, -4, 1, -1,
    12, 12, 5, 3, 10, 1, 2, 0, 5, 32, 0, 5, -2, -3, 22, 25,
    4, 11, -2, -2, -30, -1, -13, -6, 4, -1, 0, -5, 2, -5, -2, 0,
    3, 29, -15, 5, 4, -5, 29, 21, -2, 7, 1, -3, 9, 6, -3, 0,
    -7, 2, 40, 5, -14, -1, -5, 1, 1, 17, 10, -1, 5, -2, 21, 1,
    -3, 1, -3, -4, 1, 1, 1, 6, 3, 4, -1, -5, -4, -5, -5, -3,
    -7, -7, -4, -8, -4, 2, 3, -3, -2, 3, -3, -3, 4, -5, 1, 5,
    1, 2, -4, 0, 0, 2, 2, 5, -5, 0, -3, -5, 0, -5, 4, 1,
    1, 5, -3, -1, -68, -5, -40, -1, 7, 13, -8, -3, 3, 6, 5, 0,
    13, 2, -71, 10, -2, 0, 6, 33, 0, -4, -1, 3, -6, 2, -4, -3,
    2, 5, -2, -3, -6, -3, -5, -1, 1, -6, 5, 4, -6, -3, 2, -1,
    -2, -4, 3, -5, 4, 0, 0, 5, -3, -5, -3, 5, -25, 0, -8, 3,
    1, -3, 4, -2, 4, -5, -6, 2, 3, 0, -7, 3, -3, -1, -2, -1,
    1, -3, -7, 2, -5, 5, -9, -2, -9, -6, 2, 3, 2, 6, -2, 2,
];
const AS2: f32 = 7.266_435e-4;
const AB2: [f32; 12] = [
    0.404497, 0.036798, -0.094094, 0.324751, 0.183611, -0.134990, -0.147156, -0.170937,
    -0.005930, -0.165182, 0.035713, -0.038154,
];
const AA2: f32 = 15.765_051;

const AW3: [i8; 12] = [-127, 114, 54, 42, 44, -126, 20, 22, 63, -24, -7, 2];
const AS3: f32 = 6.936_418e-4;
const AB3: f32 = 0.053129;

#[inline]
fn predict_sdf_ao_scalar(xq: &[i8; AO_FEATURES]) -> f64 {
    let mut h1q = [0_i8; 24];
    for (o, slot) in h1q.iter_mut().enumerate() {
        let row = &AW1[o * 16..(o + 1) * 16];
        let acc: i32 = xq
            .iter()
            .zip(row.iter())
            .map(|(&x, &w)| i32::from(x) * i32::from(w))
            .sum();
        let v = (acc as f32) * AS1 + AB1[o];
        if v > 0.0 {
            *slot = (v * AA1).round().clamp(0.0, 127.0) as i8;
        }
    }
    let mut acc3 = 0_i32;
    for (o, &w3) in AW3.iter().enumerate() {
        let row = &AW2[o * 24..(o + 1) * 24];
        let acc: i32 = h1q
            .iter()
            .zip(row.iter())
            .map(|(&x, &w)| i32::from(x) * i32::from(w))
            .sum();
        let v = (acc as f32) * AS2 + AB2[o];
        if v > 0.0 {
            let h2 = (v * AA2).round().clamp(0.0, 127.0) as i32;
            acc3 += h2 * i32::from(w3);
        }
    }
    let logit = f64::from((acc3 as f32) * AS3 + AB3).clamp(-12.0, 12.0);
    1.0 / (1.0 + (-logit).exp())
}

/// Evaluate noise-free, rotation-invariant 13-tap Multi-Cone Fast-SDF-AO in `[0.0, 1.0]`
/// (`1.0` = unoccluded, `0.0` = fully occluded cavity).
#[inline]
#[must_use]
pub fn eval_fast_sdf_ao(
    sdf: &SdfGrid,
    bb_min: [f32; 3],
    bb_inv_size: [f32; 3],
    p_hi: Vec3,
    n_hi: Vec3,
    n_low: Vec3,
    ao_radius: f32,
) -> f64 {
    let px = p_hi.x as f32;
    let py = p_hi.y as f32;
    let pz = p_hi.z as f32;
    let nx = n_hi.x as f32;
    let ny = n_hi.y as f32;
    let nz = n_hi.z as f32;

    const INV_15: f32 = 1.0 / 1.5;

    // 1. 4 axial SDF taps along surface normal
    const AXIAL_R: [f32; 4] = [0.06, 0.16, 0.36, 0.75];
    let mut ax = [0.0_f32; 4];
    for (dst, &rf) in ax.iter_mut().zip(AXIAL_R.iter()) {
        let r = rf * ao_radius;
        let inv_r = 1.0 / r;
        *dst = (sdf.sample_f32(px + nx * r, py + ny * r, pz + nz * r) * inv_r).clamp(0.0, 1.5)
            * INV_15;
    }

    // Orthonormal tangent basis in f32
    let (tx, ty, tz) = if nz.abs() < 0.9 {
        let il = (nx * nx + ny * ny).sqrt().max(1e-12).recip();
        (-ny * il, nx * il, 0.0_f32)
    } else {
        let il = (ny * ny + nz * nz).sqrt().max(1e-12).recip();
        (0.0_f32, -nz * il, ny * il)
    };
    let bx = ny * tz - nz * ty;
    let by = nz * tx - nx * tz;
    let bz = nx * ty - ny * tx;

    // 2. 4 tilted mid-ring taps (45° off normal), sorted for azimuth invariance
    let r_mid = 0.22 * ao_radius;
    let inv_mid = 1.0 / r_mid;
    let c45 = std::f32::consts::FRAC_1_SQRT_2 * r_mid;
    let mnx = px + nx * c45;
    let mny = py + ny * c45;
    let mnz = pz + nz * c45;
    let mid_v = [
        (sdf.sample_f32(mnx + tx * c45, mny + ty * c45, mnz + tz * c45) * inv_mid).clamp(0.0, 1.5)
            * INV_15,
        (sdf.sample_f32(mnx - tx * c45, mny - ty * c45, mnz - tz * c45) * inv_mid).clamp(0.0, 1.5)
            * INV_15,
        (sdf.sample_f32(mnx + bx * c45, mny + by * c45, mnz + bz * c45) * inv_mid).clamp(0.0, 1.5)
            * INV_15,
        (sdf.sample_f32(mnx - bx * c45, mny - by * c45, mnz - bz * c45) * inv_mid).clamp(0.0, 1.5)
            * INV_15,
    ];
    let ms = sort4_f32(mid_v);

    // 3. 4 tilted far-ring taps (55° off normal), sorted for azimuth invariance
    let r_far = 0.55 * ao_radius;
    let inv_far = 1.0 / r_far;
    let c55 = 0.573_576_45_f32 * r_far;
    let s55 = 0.579_228_f32 * r_far;
    let fnx = px + nx * c55;
    let fny = py + ny * c55;
    let fnz = pz + nz * c55;
    let tpb_x = (tx + bx) * s55;
    let tpb_y = (ty + by) * s55;
    let tpb_z = (tz + bz) * s55;
    let tmb_x = (tx - bx) * s55;
    let tmb_y = (ty - by) * s55;
    let tmb_z = (tz - bz) * s55;
    let far_v = [
        (sdf.sample_f32(fnx + tpb_x, fny + tpb_y, fnz + tpb_z) * inv_far).clamp(0.0, 1.5)
            * INV_15,
        (sdf.sample_f32(fnx + tmb_x, fny + tmb_y, fnz + tmb_z) * inv_far).clamp(0.0, 1.5)
            * INV_15,
        (sdf.sample_f32(fnx - tmb_x, fny - tmb_y, fnz - tmb_z) * inv_far).clamp(0.0, 1.5)
            * INV_15,
        (sdf.sample_f32(fnx - tpb_x, fny - tpb_y, fnz - tpb_z) * inv_far).clamp(0.0, 1.5)
            * INV_15,
    ];
    let fs = sort4_f32(far_v);

    // 4. Sub-voxel near probe + context features
    let vox_f = sdf.voxel as f32;
    let r_near = (vox_f * 1.5).max(1e-5);
    let d_near = (sdf.sample_f32(px + nx * r_near, py + ny * r_near, pz + nz * r_near) / r_near)
        .clamp(0.0, 1.5)
        * INV_15;
    let voxel_ratio = (vox_f / ao_radius.max(1e-5) * 4.0).clamp(0.0, 1.0);
    let n_align =
        (nx * (n_low.x as f32) + ny * (n_low.y as f32) + nz * (n_low.z as f32)).clamp(0.0, 1.0);

    let rx = ((px - bb_min[0]) * bb_inv_size[0]).clamp(0.0, 1.0);
    let ry = ((py - bb_min[1]) * bb_inv_size[1]).clamp(0.0, 1.0);
    let rz = ((pz - bb_min[2]) * bb_inv_size[2]).clamp(0.0, 1.0);
    let bbox_interior =
        (rx.min(1.0 - rx).min(ry.min(1.0 - ry)).min(rz.min(1.0 - rz)) * 2.0).clamp(0.0, 1.0);

    let feat = [
        ax[0],
        ax[1],
        ax[2],
        ax[3],
        ms[0],
        ms[1],
        ms[2],
        ms[3],
        fs[0],
        fs[1],
        fs[2],
        fs[3],
        d_near,
        voxel_ratio,
        n_align,
        bbox_interior,
    ];
    let mut xq = [0_i8; AO_FEATURES];
    for (dst, &val) in xq.iter_mut().zip(feat.iter()) {
        *dst = (val * 127.0).round().clamp(-127.0, 127.0) as i8;
    }
    predict_sdf_ao_scalar(&xq)
}
