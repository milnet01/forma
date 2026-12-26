//! Procedural vertex color baker (`COLOR_0`) for stylized, retro, low-poly, and untextured props.
//!
//! Addresses Sculta issue #65 (vertex color / `COLOR_0` support for stylized games):
//! - **Fast-SDF-AO (default, `wrong-nebula/Fast-SDF-AO` + Hullyeah `int8` calibrator):**
//!   3D exact Felzenszwalb-Huttenlocher EDT + 13-tap rotation-invariant hemisphere SDF cone AO
//!   with zero Monte Carlo grain — orders of magnitude faster on mid/high-poly meshes.
//! - **BVH Raytraced AO (`AoMode::Raytrace`):** deterministic Fibonacci-hemisphere BVH occlusion.
//! - **Z-height vertical gradient**, **directional / N-step toon cel ramp**, and **convex edge wear**.
//!
//! Output colors are **linear RGBA** `[r, g, b, a]` ready for glTF 2.0 `COLOR_0`.

use crate::bvh::TriBvh;
use crate::sdf_ao::{eval_fast_sdf_ao, SdfGrid};
use crate::{GameError, Result};
use sculta_core::math::{Aabb, Vec3};
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AoMode {
    /// Noise-free Fast-SDF-AO (3D exact EDT + 13-tap calibrated `int8` Multi-Cone SDF-AO).
    #[default]
    FastSdf,
    /// Deterministic Fibonacci-hemisphere BVH raytraced AO.
    Raytrace,
}

impl FromStr for AoMode {
    type Err = GameError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sdf" | "fast_sdf" | "fast-sdf" => Ok(Self::FastSdf),
            "raytrace" | "ray" | "bvh" => Ok(Self::Raytrace),
            other => Err(GameError::InvalidOption(format!(
                "unknown AO mode '{other}' (expected: fast_sdf, raytrace)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BakeOptions {
    /// Ambient occlusion solver (`FastSdf` default for noise-free speed, or `Raytrace` BVH).
    pub ao_mode: AoMode,
    /// 3D SDF grid resolution along the longest axis for `FastSdf` (`24..=64`, default `40`).
    pub sdf_dim: usize,
    /// Number of Fibonacci hemisphere rays per face-corner when `ao_mode == Raytrace` (`0` disables AO).
    pub ao_rays: usize,
    /// AO radius as a fraction of the mesh bounding-box diagonal (default `0.45`).
    pub ao_radius_factor: f64,
    /// AO darkening intensity in `[0.0, 1.0]` (default `0.55`).
    pub ao_strength: f64,
    /// Display sRGB tint at the bottom of the bounding box (default `[0.78, 0.80, 0.86]`).
    pub bottom_tint_srgb: [f32; 3],
    /// Display sRGB tint at the top of the bounding box (default `[1.0, 1.0, 1.0]`).
    pub top_tint_srgb: [f32; 3],
    /// Strength of the vertical Z gradient in `[0.0, 1.0]` (default `0.35`).
    pub gradient_strength: f64,
    /// Directional sun vector in Sculta Z-up space (default `[0.55, -0.45, 0.70]`).
    pub sun_dir: [f64; 3],
    /// Optional quantized cel-shading steps (e.g., `Some(3)` for 3-band toon shading, `None` for smooth).
    pub toon_steps: Option<u8>,
    /// Directional/toon lighting influence in `[0.0, 1.0]` (default `0.35`).
    pub light_strength: f64,
    /// Convex rim edge-wear highlight boost in `[0.0, 1.0]` (default `0.15`).
    pub edge_wear_strength: f64,
}

impl Default for BakeOptions {
    fn default() -> Self {
        Self {
            ao_mode: AoMode::FastSdf,
            sdf_dim: 40,
            ao_rays: 16,
            ao_radius_factor: 0.45,
            ao_strength: 0.55,
            bottom_tint_srgb: [0.78, 0.80, 0.86],
            top_tint_srgb: [1.0, 1.0, 1.0],
            gradient_strength: 0.35,
            sun_dir: [0.55, -0.45, 0.70],
            toon_steps: None,
            light_strength: 0.35,
            edge_wear_strength: 0.15,
        }
    }
}

#[inline]
pub(crate) fn srgb_to_linear_f32(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Generate deterministic cosine-weighted Fibonacci hemisphere directions around `+Z`.
fn fibonacci_hemisphere(count: usize) -> Vec<Vec3> {
    if count == 0 {
        return Vec::new();
    }
    let golden_angle = PI * (3.0 - 5.0_f64.sqrt());
    (0..count)
        .map(|i| {
            let z = ((i as f64 + 0.5) / count as f64).clamp(0.05, 0.999);
            let r = (1.0 - z * z).max(0.0).sqrt();
            let theta = golden_angle * (i as f64);
            Vec3::new(r * theta.cos(), r * theta.sin(), z)
        })
        .collect()
}

/// Compute per-vertex convex dihedral edge sharpness in `[0.0, 1.0]`.
fn compute_vertex_convexity(mesh: &PolyMesh) -> Vec<f64> {
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    let face_normals: Vec<Vec3> = (0..mesh.faces.len())
        .map(|fi| mesh.face_normal(fi))
        .collect();
    let face_centers: Vec<Vec3> = mesh
        .faces
        .iter()
        .map(|f| {
            let mut acc = Vec3::ZERO;
            for &vi in &f.verts {
                acc += mesh.verts[vi];
            }
            if f.verts.is_empty() {
                Vec3::ZERO
            } else {
                acc / (f.verts.len() as f64)
            }
        })
        .collect();

    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let a = f.verts[i];
            let b = f.verts[(i + 1) % k];
            let key = if a < b { (a, b) } else { (b, a) };
            edge_faces.entry(key).or_default().push(fi);
        }
    }

    let mut vert_sharpness = vec![0.0_f64; mesh.verts.len()];
    for ((a, b), fis) in edge_faces {
        if fis.len() != 2 {
            continue;
        }
        let f0 = fis[0];
        let f1 = fis[1];
        let n0 = face_normals[f0];
        let n1 = face_normals[f1];
        if n0.len_sq() <= 1e-12 || n1.len_sq() <= 1e-12 {
            continue;
        }
        let dot = n0.dot(n1).clamp(-1.0, 1.0);
        let c01 = face_centers[f1] - face_centers[f0];
        if c01.dot(n0) < -1e-7 {
            let sharpness = ((1.0 - dot) * 0.5).clamp(0.0, 1.0);
            vert_sharpness[a] = vert_sharpness[a].max(sharpness);
            vert_sharpness[b] = vert_sharpness[b].max(sharpness);
        }
    }
    vert_sharpness
}

/// Bake linear RGBA vertex colors (`COLOR_0`) for every face corner of `mesh`.
///
/// Uses Fast-SDF-AO (`SdfGrid` + calibrated `int8` Multi-Cone SDF-AO) by default for
/// noise-free speed, or BVH-accelerated Fibonacci-hemisphere raytracing when `AoMode::Raytrace`.
#[must_use]
pub fn bake_vertex_colors(mesh: &PolyMesh, opts: &BakeOptions) -> Vec<Vec<[f32; 4]>> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Vec::new();
    }

    let bb: Aabb = mesh.aabb();
    let sz = bb.size();
    let diag = sz.len().max(1e-4);
    let ao_radius = (diag * opts.ao_radius_factor.clamp(0.05, 5.0)).max(1e-3);
    let ray_eps = diag * 1e-3;
    let z_span = (bb.max.z - bb.min.z).max(1e-6);
    let ao_enabled = opts.ao_strength > 1e-4 && (opts.ao_mode == AoMode::FastSdf || opts.ao_rays > 0);

    let sdf_grid = if ao_enabled && opts.ao_mode == AoMode::FastSdf {
        Some(SdfGrid::build(mesh, opts.sdf_dim))
    } else {
        None
    };
    let bvh = if ao_enabled && opts.ao_mode == AoMode::Raytrace {
        Some(TriBvh::from_polymesh(mesh))
    } else {
        None
    };

    let bb_min_f = [bb.min.x as f32, bb.min.y as f32, bb.min.z as f32];
    let bb_inv_sz_f = [
        1.0 / (sz.x as f32).max(1e-5),
        1.0 / (sz.y as f32).max(1e-5),
        1.0 / (sz.z as f32).max(1e-5),
    ];

    let hemi = if bvh.is_some() {
        fibonacci_hemisphere(opts.ao_rays.min(64))
    } else {
        Vec::new()
    };
    let corner_normals = mesh.compute_corner_normals();
    let vert_convexity = if opts.edge_wear_strength > 1e-4 {
        compute_vertex_convexity(mesh)
    } else {
        vec![0.0; mesh.verts.len()]
    };

    let sun_raw = Vec3::new(opts.sun_dir[0], opts.sun_dir[1], opts.sun_dir[2]);
    let sun_dir = if sun_raw.len_sq() > 1e-12 {
        sun_raw.normalized()
    } else {
        Vec3::new(0.55, -0.45, 0.70).normalized()
    };

    let bot_lin = [
        f64::from(srgb_to_linear_f32(opts.bottom_tint_srgb[0])),
        f64::from(srgb_to_linear_f32(opts.bottom_tint_srgb[1])),
        f64::from(srgb_to_linear_f32(opts.bottom_tint_srgb[2])),
    ];
    let top_lin = [
        f64::from(srgb_to_linear_f32(opts.top_tint_srgb[0])),
        f64::from(srgb_to_linear_f32(opts.top_tint_srgb[1])),
        f64::from(srgb_to_linear_f32(opts.top_tint_srgb[2])),
    ];
    let grad_s = opts.gradient_strength.clamp(0.0, 1.0);
    let ao_s = opts.ao_strength.clamp(0.0, 1.0);
    let light_s = opts.light_strength.clamp(0.0, 1.0);
    let wear_s = opts.edge_wear_strength.clamp(0.0, 1.0);

    mesh.faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            let f_norm = mesh.face_normal(fi);
            let f_norm_u = if f_norm.len_sq() > 1e-12 {
                f_norm.normalized()
            } else {
                Vec3::Z
            };
            let mut face_cols = Vec::with_capacity(f.verts.len());
            for (ci, &vi) in f.verts.iter().enumerate() {
                let p = mesh.verts[vi];
                let n = corner_normals
                    .get(fi)
                    .and_then(|cn| cn.get(ci))
                    .copied()
                    .unwrap_or(f_norm_u);
                let n_unit = if n.len_sq() > 1e-12 {
                    n.normalized()
                } else {
                    f_norm_u
                };

                let ao_factor = if let Some(sdf) = &sdf_grid {
                    let vis = eval_fast_sdf_ao(
                        sdf,
                        bb_min_f,
                        bb_inv_sz_f,
                        p,
                        n_unit,
                        f_norm_u,
                        ao_radius as f32,
                    );
                    (1.0 - ao_s) + ao_s * vis
                } else if let Some(tree) = &bvh {
                    let ref_up = if n_unit.z.abs() < 0.9 {
                        Vec3::Z
                    } else {
                        Vec3::X
                    };
                    let tangent = ref_up.cross(n_unit).normalized();
                    let bitangent = n_unit.cross(tangent).normalized();
                    let ray_orig = p + (n_unit + f_norm_u).normalized() * ray_eps;
                    let mut hits = 0usize;
                    for &local_d in &hemi {
                        let dir = (tangent * local_d.x + bitangent * local_d.y + n_unit * local_d.z)
                            .normalized();
                        if tree.any_hit(ray_orig, dir, ray_eps * 0.25, ao_radius) {
                            hits += 1;
                        }
                    }
                    let occ = hits as f64 / hemi.len().max(1) as f64;
                    1.0 - ao_s * occ
                } else {
                    1.0
                };

                // 2. Vertical Z gradient
                let z_t = ((p.z - bb.min.z) / z_span).clamp(0.0, 1.0);
                let grad_rgb = [
                    1.0 + grad_s * ((bot_lin[0] + (top_lin[0] - bot_lin[0]) * z_t) - 1.0),
                    1.0 + grad_s * ((bot_lin[1] + (top_lin[1] - bot_lin[1]) * z_t) - 1.0),
                    1.0 + grad_s * ((bot_lin[2] + (top_lin[2] - bot_lin[2]) * z_t) - 1.0),
                ];

                // 3. Directional sun / toon cel ramp
                let half_lambert = (n_unit.dot(sun_dir) * 0.5 + 0.5).clamp(0.0, 1.0);
                let ramp = match opts.toon_steps {
                    Some(steps) if steps >= 2 => {
                        let s = f64::from(steps - 1);
                        (half_lambert * s).round() / s
                    }
                    _ => half_lambert,
                };
                let light_mult = (1.0 - light_s) + light_s * (0.45 + 0.55 * ramp);

                // 4. Convex edge-wear highlight
                let wear_boost = 1.0 + wear_s * vert_convexity.get(vi).copied().unwrap_or(0.0);

                let shade = ao_factor * light_mult * wear_boost;
                face_cols.push([
                    (grad_rgb[0] * shade).clamp(0.0, 1.0) as f32,
                    (grad_rgb[1] * shade).clamp(0.0, 1.0) as f32,
                    (grad_rgb[2] * shade).clamp(0.0, 1.0) as f32,
                    1.0_f32,
                ]);
            }
            face_cols
        })
        .collect()
}
