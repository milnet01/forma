//! Look at, compare and check GLB files that hold a skeleton and animation clips.
//!
//! The reader, posing and renderer are AtawimaS's sculta-rig, without the building of its own character.

pub mod check;
pub mod diff;
mod geom;
pub mod glb;
mod raster;
pub mod rig;

use glam::{Mat3, Vec3};
use glb::Glb;
use raster::{Camera, Lights};
use rig::Rig;
use std::f32::consts::{FRAC_1_PI, SQRT_2};

/// Most pixels of one picture, all frames together.
pub const MAX_PIXELS: usize = 16_000_000;
/// Most frames of one strip.
pub const MAX_FRAMES: usize = 64;

/// Which moment of a file to draw.
pub enum Moment<'a> {
    /// The pose the file is stored in.
    Rest,
    /// A clip at a time in seconds.
    At(&'a str, f64),
    /// This many moments of a clip, evenly spread from its start to its end, side by side.
    Strip(&'a str, usize),
}

pub struct View<'a> {
    pub moment: Moment<'a>,
    /// Names of the mesh nodes to draw; empty draws every one in the scene.
    pub show: &'a [String],
    /// Degrees around the upright axis: 0 is the front, 90 the model's left side.
    pub yaw: f32,
    /// Degrees above the horizon.
    pub pitch: f32,
    /// Pixels a side, for each frame.
    pub size: usize,
}

/// An RGBA picture, straight alpha.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Draw the file. Every frame has the same scale and centre, so movement shows.
pub fn view(g: &Glb, view: &View) -> Result<Picture, String> {
    let rig = Rig::new(g)?;
    let (clip, times) = match view.moment {
        Moment::Rest => (None, vec![0.0]),
        Moment::At(clip, time) => {
            let i = rig.clip(clip)?;
            let c = &rig.clips[i];
            if !(c.t0 - 1e-6..=c.t1 + 1e-6).contains(&time) {
                return Err(format!("clip '{clip}' runs from {:.3} to {:.3} s, not {time}", c.t0, c.t1));
            }
            (Some(i), vec![time])
        }
        Moment::Strip(clip, frames) => {
            let i = rig.clip(clip)?;
            if !(2..=MAX_FRAMES).contains(&frames) {
                return Err(format!("a strip has 2 to {MAX_FRAMES} frames, got {frames}"));
            }
            let (t0, t1) = (rig.clips[i].t0, rig.clips[i].t1);
            (Some(i), (0..frames).map(|k| t0 + (t1 - t0) * k as f64 / (frames - 1) as f64).collect())
        }
    };
    let pixels = view.size.checked_mul(view.size).and_then(|n| n.checked_mul(times.len()));
    if view.size == 0 || pixels.is_none_or(|n| n > MAX_PIXELS) {
        return Err(format!("the picture may hold 1 to {MAX_PIXELS} pixels; use a smaller size or fewer frames"));
    }
    if let Some(name) = view.show.iter().find(|s| !rig.meshes.iter().any(|m| m.name == **s)) {
        let names: Vec<&str> = rig.meshes.iter().map(|m| m.name.as_str()).collect();
        return Err(format!("no mesh node '{name}'; there are: {}", names.join(", ")));
    }
    let show = |node: usize| {
        if view.show.is_empty() { rig.in_scene[node] } else { view.show.contains(&rig.nodes[node].name) }
    };
    // One frame in memory at a time: each is read once for the camera, then once to draw.
    let mut textures = glb::Textures::default();
    let mut frame = |time: f64| glb::load(g, &show, &rig.pose(clip, time), &mut textures);
    let (side, up, away) = directions(view);
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for &time in &times {
        for p in frame(time)?.iter().flat_map(|prim| &prim.pos).filter(|p| p.is_finite()) {
            let q = Vec3::new(p.dot(side), p.dot(up), p.dot(away));
            lo = lo.min(q);
            hi = hi.max(q);
        }
    }
    if lo.x > hi.x {
        return Err("there is no mesh to draw".into());
    }
    let mid = (lo + hi) / 2.0;
    let span = ((hi.x - lo.x).max(hi.y - lo.y) * 1.08).max(1e-6);
    if !span.is_finite() {
        return Err("the model is too large to draw".into());
    }
    let camera = Camera {
        right: side,
        up,
        fwd: away,
        center: side * mid.x + up * mid.y + away * mid.z,
        span: (span, span),
        size: (view.size, view.size),
    };
    let width = view.size * times.len();
    let mut rgba = vec![0; width * view.size * 4];
    let mut samples = 0;
    for (k, &time) in times.iter().enumerate() {
        let one = raster::render(&frame(time)?, &camera, &lights(), &mut samples)?;
        for (y, row) in one.chunks_exact(view.size * 4).enumerate() {
            let at = (y * width + k * view.size) * 4;
            rgba[at..at + row.len()].copy_from_slice(row);
        }
    }
    Ok(Picture { width, height: view.size, rgba })
}

/// To the right of the picture, to its top, and away from the camera.
fn directions(view: &View) -> (Vec3, Vec3, Vec3) {
    let turn = Mat3::from_rotation_y(view.yaw.to_radians()) * Mat3::from_rotation_x(-view.pitch.to_radians());
    (turn * Vec3::X, turn * Vec3::Y, turn * Vec3::NEG_Z)
}

/// Two lamps in front, left and right, and a little light from everywhere.
fn lights() -> Lights {
    let toward = |rx: f32, ry: f32| {
        Mat3::from_rotation_y(ry.to_radians()) * Mat3::from_rotation_x(-rx.to_radians()) * Vec3::Z
    };
    Lights {
        suns: vec![(toward(40.0, -35.0), 4.0 * FRAC_1_PI), (toward(40.0, 40.0), 1.5 * FRAC_1_PI)],
        ambient: 0.15,
        exposure: SQRT_2,
    }
}

impl Picture {
    /// The picture as a PNG file.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&self.rgba).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }
}
