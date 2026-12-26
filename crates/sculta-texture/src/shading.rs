//! Studio lighting of one preview pixel: glTF's metal and roughness model (GGX highlights)
//! under a key light, a fill light and a painted studio surrounding, then a filmic tone
//! curve. Ported from upstream pull request #41 by arvelvale.
//!
//! Directions are in view space: x right, y up, z away from the eye. Colours are linear.

use crate::glb::{dot, normalize, scale, sub};
use std::f64::consts::PI;

/// What a surface point is made of, after its maps are applied.
pub struct Surface {
    pub base: [f64; 3],
    pub metallic: f64,
    pub roughness: f64,
    /// 1 is open to the surroundings, 0 fully covered. The two lamps ignore it.
    pub occlusion: f64,
    /// Index of refraction; 1.5 for most plastics and glass.
    pub ior: f64,
    pub emissive: [f64; 3],
}

struct Lamp {
    toward: [f64; 3],
    color: [f64; 3],
}

const KEY: Lamp = Lamp {
    toward: [0.48, 0.66, -0.58],
    color: [1.48, 1.43, 1.36],
};
const FILL: Lamp = Lamp {
    toward: [-0.66, 0.28, -0.68],
    color: [0.44, 0.48, 0.55],
};

/// Light scattered onto a surface facing straight down, and straight up.
const FLOOR_LIGHT: [f64; 3] = [0.34, 0.34, 0.36];
const CEILING_LIGHT: [f64; 3] = [0.86, 0.90, 0.97];
const AMBIENT_GAIN: f64 = 0.72;
const EXPOSURE: f64 = 0.72;

/// Light leaving the point towards the eye. `n` and `to_eye` are unit vectors.
pub fn shade(s: &Surface, n: [f64; 3], to_eye: [f64; 3]) -> [f64; 3] {
    let metallic = s.metallic.clamp(0.0, 1.0);
    // Below this a highlight is smaller than a pixel.
    let roughness = s.roughness.clamp(0.05, 1.0);
    let alpha = roughness * roughness;
    let n_eye = dot(n, to_eye).clamp(0.02, 1.0);
    let f_plain = ((s.ior - 1.0) / (s.ior + 1.0)).powi(2);
    let f0 = s.base.map(|b| f_plain + (b - f_plain) * metallic);
    let diffuse = s.base.map(|b| b * (1.0 - metallic));
    // Light that bounces between the bumps of a rough metal, which GGX alone loses.
    let bounce = f0.map(|f| 1.0 + f * 0.45 * roughness * metallic);

    let mut out = s.emissive;
    for lamp in [&KEY, &FILL] {
        let toward = normalize(lamp.toward).unwrap_or(lamp.toward);
        let n_lamp = dot(n, toward);
        if n_lamp <= 0.0 {
            continue;
        }
        let half = normalize(sub(toward, scale(to_eye, -1.0))).unwrap_or(n);
        let highlight = ggx(dot(n, half).max(0.0), n_lamp, n_eye, alpha);
        let grazing = (1.0 - dot(to_eye, half).clamp(0.0, 1.0)).powi(5);
        for k in 0..3 {
            let f = f0[k] + (1.0 - f0[k]) * grazing;
            out[k] += lamp.color[k] * n_lamp * (diffuse[k] / PI * (1.0 - f) + highlight * f * bounce[k]);
        }
    }

    let up = 0.5 + 0.5 * n[1];
    let mirror = sub(scale(n, 2.0 * dot(n, to_eye)), to_eye);
    let around = surroundings(mirror[0], mirror[1], alpha, roughness);
    let grazing = (1.0 - n_eye).powi(5);
    let f0_max = f0.iter().copied().fold(0.0, f64::max);
    let rough_loss = 1.0 - 0.25 * roughness * (1.0 - f0_max);
    for k in 0..3 {
        let f = f0[k] + (f0[k].max(1.0 - roughness) - f0[k]) * grazing;
        let ambient = mix(FLOOR_LIGHT[k], CEILING_LIGHT[k], up) * AMBIENT_GAIN;
        let scattered = diffuse[k] * (1.0 - f) * ambient;
        out[k] += s.occlusion * (scattered + around[k] * f * bounce[k] * rough_loss);
    }
    out
}

/// GGX highlight strength: how many bumps face the half vector, times how many are unshadowed.
fn ggx(n_half: f64, n_lamp: f64, n_eye: f64, alpha: f64) -> f64 {
    let a2 = alpha * alpha;
    let d = n_half * n_half * (a2 - 1.0) + 1.0;
    let facing = a2 / (PI * d * d).max(1e-9);
    // Hammon's approximation of the height-correlated Smith term.
    let shadow = n_lamp * (n_eye * (1.0 - alpha) + alpha) + n_eye * (n_lamp * (1.0 - alpha) + alpha);
    facing * 0.5 / shadow.max(1e-5)
}

/// The studio a reflection shows in direction (x right, y up), blurred by `alpha`: a floor and
/// a bright ceiling, a dark horizon, a warm softbox, a cool strip light and a floor card.
fn surroundings(x: f64, y: f64, alpha: f64, roughness: f64) -> [f64; 3] {
    let sky = smoothstep(-0.22 - 0.55 * alpha, 0.24 + 0.55 * alpha, y);
    let horizon = (1.0 - ((y + 0.05).abs() / (0.12 + 0.52 * alpha)).min(1.0)).powi(2);
    let keep = 1.0 - horizon * 0.52 * (1.0 - 0.85 * roughness);
    let panel = |width: f64, dist2: f64, blur: f64| (width / (width + dist2)).powi(2) / (1.0 + blur * alpha);
    let softbox = panel(
        0.10 + 0.90 * alpha,
        (x - 0.42).powi(2) * 1.15 + (y - 0.56).powi(2) * 1.55,
        3.2,
    );
    let strip = panel(
        0.09 + 0.85 * alpha,
        (x + 0.78).powi(2) * 2.5 + (y - 0.12).powi(2) * 0.48,
        3.0,
    );
    let card = 0.18 / (0.35 + alpha + (x - 0.55).powi(2) + (y + 0.58).powi(2));
    const FLOOR: [f64; 3] = [0.24, 0.23, 0.23];
    const CEILING: [f64; 3] = [0.78, 0.83, 0.91];
    const SOFTBOX: [f64; 3] = [2.25, 2.16, 2.02];
    const STRIP: [f64; 3] = [1.20, 1.34, 1.58];
    const CARD: [f64; 3] = [0.52, 0.48, 0.44];
    [0, 1, 2].map(|k| {
        mix(FLOOR[k], CEILING[k], sky) * keep + SOFTBOX[k] * softbox + STRIP[k] * strip + CARD[k] * card
    })
}

/// Narkowicz's fit of the ACES film curve: bright light fades to white instead of clipping.
pub fn tone_map(c: f64) -> f64 {
    let x = c.max(0.0) * EXPOSURE;
    ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn smoothstep(lo: f64, hi: f64, x: f64) -> f64 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
