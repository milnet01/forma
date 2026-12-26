//! Outputs: normal map, PNG files, contact sheet.

/// Images of a rendered texture, `res`x`res`, row 0 = top of the image (v = 0).
pub struct Images {
    pub res: u32,
    pub base: Vec<[f32; 3]>, // sRGB colour 0..1
    pub alpha: Option<Vec<f32>>,
    /// Emitted colour (sRGB, 0..[`crate::MAX_EMIT`]: above 1 is a brighter glow) when the
    /// `.ftex` sets `emit`.
    pub emit: Option<Vec<[f32; 3]>>,
    /// Extension outputs the `.ftex` sets: (index in [`crate::EXTRAS`], plane; a float output
    /// repeats its value in the 3 components), clamped to their range.
    pub extras: Vec<(usize, Vec<[f32; 3]>)>,
    pub rough: Vec<f32>,
    pub metal: Vec<f32>,
    pub height: Vec<f32>, // 0..1
    pub tile: bool,
    /// Axes that repeat (u, v).
    pub wrap: [bool; 2],
    pub bump: f32, // relief strength (`bump` header, default 1)
}

/// Tangent-space normal map, glTF/OpenGL convention (+X right, +Y image up, +Z out), derived
/// from `height` by central differences (wrap when tiled, else clamp). Resolution-independent
/// scale: slope = dH/duv * bump * 0.03. Returns unit vectors in [-1,1].
pub fn normals(img: &Images) -> Vec<[f32; 3]> {
    let res = img.res as usize;
    if res == 0 {
        return Vec::new();
    }
    let h = &img.height;
    // (H[i+1] - H[i-1]) * res / 2 = dH/duv, then the relief factor.
    let k = res as f32 * 0.5 * img.bump * 0.03;
    let prev = |i: usize, tile: bool| {
        if i > 0 {
            i - 1
        } else if tile {
            res - 1
        } else {
            0
        }
    };
    let next = |i: usize, tile: bool| {
        if i + 1 < res {
            i + 1
        } else if tile {
            0
        } else {
            res - 1
        }
    };
    let [tx, ty] = img.wrap;
    let mut out = vec![[0.0f32, 0.0, 1.0]; res * res];
    crate::par::rows(&mut out, res, |y, row| {
        let (yu, yd) = (prev(y, ty), next(y, ty)); // yu = row above (smaller v = +Y)
        for (x, n) in row.iter_mut().enumerate() {
            let sx = (h[y * res + next(x, tx)] - h[y * res + prev(x, tx)]) * k;
            // +Y = image up = decreasing row index.
            let sy = (h[yu * res + x] - h[yd * res + x]) * k;
            let inv = 1.0 / (sx * sx + sy * sy + 1.0).sqrt();
            *n = [-sx * inv, -sy * inv, inv];
        }
    });
    out
}

use crate::util::q8;

/// The pictures of a material as PNG files in memory, by what each holds: `base` (RGBA with
/// `alpha`), `orm` (red 1, green roughness, blue metal), `normal` and, with `emit`, `emissive`.
pub fn maps(img: &Images) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let rgb = |planes: &[[f32; 3]]| -> Vec<u8> { planes.iter().flat_map(|c| c.map(q8)).collect() };
    let (base, ch): (Vec<u8>, u8) = match &img.alpha {
        Some(a) => {
            let pixel = |(c, &a): (&[f32; 3], &f32)| [q8(c[0]), q8(c[1]), q8(c[2]), q8(a)];
            (img.base.iter().zip(a).flat_map(pixel).collect(), 4)
        }
        None => (rgb(&img.base), 3),
    };
    let orm: Vec<u8> = img.rough.iter().zip(&img.metal).flat_map(|(&r, &m)| [255, q8(r), q8(m)]).collect();
    let nrm: Vec<u8> = normals(img).iter().flat_map(|v| v.map(|c| q8(c * 0.5 + 0.5))).collect();
    let mut planes = vec![("base", ch, base), ("orm", 3, orm), ("normal", 3, nrm)];
    if let Some(e) = &img.emit {
        planes.push(("emissive", 3, rgb(e)));
    }
    let pngs = crate::par::map(planes.len(), |i| crate::util::png(img.res, img.res, planes[i].1, &planes[i].2));
    planes.iter().zip(pngs).map(|(p, png)| Ok((p.0, png?))).collect()
}

const THUMB_MAX: usize = 256;
const GAP: usize = 8;
const COLS_MAX: usize = 5;
const BG: [u8; 3] = [34, 34, 34];
const FONT_SCALE: usize = 3;

/// 3x5 font, digits 0..9; each row = 3 bits, most significant bit on the left.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// Downscaled lit preview: returns (side, RGB8 pixels).
fn lit_thumb(img: &Images, normal: &[[f32; 3]]) -> (usize, Vec<u8>) {
    let res = img.res as usize;
    let n = res * res;
    if res == 0 || img.base.len() != n || normal.len() != n || img.rough.len() != n {
        return (0, Vec::new());
    }
    // Light from the top left; frame x right / y up / z out (that of the normals).
    let l = {
        let v = [-0.5f32, 0.6, 0.8];
        let inv = 1.0 / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    };
    // Blinn half vector for a viewer on +Z.
    let hv = {
        let v = [l[0], l[1], l[2] + 1.0];
        let inv = 1.0 / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    };
    let shade = |i: usize| -> [f32; 3] {
        let (nv, c) = (normal[i], img.base[i]);
        let ndl = (nv[0] * l[0] + nv[1] * l[1] + nv[2] * l[2]).max(0.0);
        let ndh = (nv[0] * hv[0] + nv[1] * hv[1] + nv[2] * hv[2]).max(0.0);
        let gloss = 1.0 - img.rough[i].clamp(0.0, 1.0);
        let spec = 0.25 * gloss * gloss * ndh.powi(32);
        let d = 0.3 + 0.8 * ndl;
        [c[0] * d + spec, c[1] * d + spec, c[2] * d + spec]
    };
    let t = res.min(THUMB_MAX);
    let mut out = vec![0u8; t * t * 3];
    crate::par::rows(&mut out, t * 3, |ty, row| {
        let y0 = ty * res / t;
        let y1 = ((ty + 1) * res / t).max(y0 + 1);
        for tx in 0..t {
            let x0 = tx * res / t;
            let x1 = ((tx + 1) * res / t).max(x0 + 1);
            let mut acc = [0.0f32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let s = shade(y * res + x);
                    acc[0] += s[0].clamp(0.0, 1.0);
                    acc[1] += s[1].clamp(0.0, 1.0);
                    acc[2] += s[2].clamp(0.0, 1.0);
                }
            }
            let inv = 1.0 / ((y1 - y0) * (x1 - x0)) as f32;
            row[tx * 3] = q8(acc[0] * inv);
            row[tx * 3 + 1] = q8(acc[1] * inv);
            row[tx * 3 + 2] = q8(acc[2] * inv);
        }
    });
    (t, out)
}

/// Filled rectangle, clipped to the sheet.
#[expect(clippy::too_many_arguments, reason = "ported from forma-tex")]
fn fill_rect(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    rw: usize,
    rh: usize,
    c: [u8; 3],
) {
    for yy in y..(y + rh).min(h) {
        for xx in x..(x + rw).min(w) {
            buf[(yy * w + xx) * 3..][..3].copy_from_slice(&c);
        }
    }
}

/// Width in pixels of the number plate.
fn label_width(seed: u32) -> usize {
    let digits = seed.checked_ilog10().unwrap_or(0) as usize + 1;
    2 * FONT_SCALE + digits * 4 * FONT_SCALE - FONT_SCALE
}

/// White number on a black plate, top-left corner at (x, y).
fn draw_label(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize, seed: u32) {
    let s = FONT_SCALE;
    let text = seed.to_string();
    let pad = s;
    let adv = 4 * s; // 3 columns + 1 of spacing
    fill_rect(
        buf,
        w,
        h,
        x,
        y,
        label_width(seed),
        2 * pad + 5 * s,
        [0, 0, 0],
    );
    for (i, d) in text.bytes().enumerate() {
        let glyph = &DIGITS[(d - b'0') as usize];
        for (gy, bits) in glyph.iter().enumerate() {
            for gx in 0..3 {
                if bits & (0b100 >> gx) != 0 {
                    fill_rect(
                        buf,
                        w,
                        h,
                        x + pad + i * adv + gx * s,
                        y + pad + gy * s,
                        s,
                        s,
                        [255, 255, 255],
                    );
                }
            }
        }
    }
}

/// Contact sheet: thumbnails (max 256 px, box-filtered) of a LIT preview
/// (base * (0.3 + 0.8*max(0, n·L)), normalised L from the top left, + a small specular by
/// 1-rough) to show colour and relief together. At most 5 columns, 8 px margins, dark grey
/// background, seed number in the top-left corner of each thumbnail (3x5 bitmap digits scaled
/// x3, white on a black plate). An RGB PNG.
pub fn contact_sheet(
    items: &[(u32, &Images, &[[f32; 3]])],
) -> Result<Vec<u8>, String> {
    let thumbs: Vec<(usize, Vec<u8>)> = crate::par::map(items.len(), |i| {
        let (_, img, nrm) = items[i];
        lit_thumb(img, nrm)
    });
    // Cell = largest thumbnail (resolutions may differ), at least as wide as the longest number
    // so the next thumbnail does not cover it.
    let cell = thumbs.iter().map(|t| t.0).max().unwrap_or(0).max(1);
    let cell = items
        .iter()
        .map(|it| label_width(it.0))
        .fold(cell, usize::max);
    let cols = items.len().clamp(1, COLS_MAX);
    let rows = items.len().div_ceil(cols).max(1);
    let w = GAP + cols * (cell + GAP);
    let h = GAP + rows * (cell + GAP);
    let mut buf: Vec<u8> = BG.iter().copied().cycle().take(w * h * 3).collect();
    for (i, ((seed, _, _), (t, px))) in items.iter().zip(&thumbs).enumerate() {
        let x0 = GAP + (i % cols) * (cell + GAP);
        let y0 = GAP + (i / cols) * (cell + GAP);
        for ty in 0..*t {
            let dst = ((y0 + ty) * w + x0) * 3;
            buf[dst..dst + t * 3].copy_from_slice(&px[ty * t * 3..(ty + 1) * t * 3]);
        }
        draw_label(&mut buf, w, h, x0, y0, *seed);
    }
    crate::util::png(w as u32, h as u32, 3, &buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dome (top left) + dip (bottom right) on a flat background.
    fn synth(res: u32, hue: f32) -> Images {
        let r = res as usize;
        let mut height = vec![0.5f32; r * r];
        let mut base = vec![[0.0f32; 3]; r * r];
        let mut rough = vec![0.0f32; r * r];
        for y in 0..r {
            for x in 0..r {
                let (u, v) = ((x as f32 + 0.5) / r as f32, (y as f32 + 0.5) / r as f32);
                let blob = |cx: f32, cy: f32| {
                    let d2 = ((u - cx).powi(2) + (v - cy).powi(2)) / 0.2f32.powi(2);
                    (1.0 - d2).max(0.0).powi(2)
                };
                height[y * r + x] = 0.5 + 0.5 * blob(0.3, 0.3) - 0.5 * blob(0.7, 0.7);
                base[y * r + x] = [0.55 + 0.3 * hue, 0.6, 0.85 - 0.3 * hue];
                rough[y * r + x] = u; // glossy on the left, matte on the right
            }
        }
        Images {
            extras: vec![],
            res,
            base,
            alpha: None,
            emit: None,
            rough,
            metal: vec![0.0; r * r],
            height,
            tile: false,
            wrap: [false; 2],
            bump: 4.0,
        }
    }

    #[test]
    fn normal_convention() {
        let res = 16u32;
        let r = res as usize;
        let flat = |f: &dyn Fn(usize, usize) -> f32| Images {
            extras: vec![],
            res,
            base: vec![[0.5; 3]; r * r],
            alpha: None,
            emit: None,
            rough: vec![0.5; r * r],
            metal: vec![0.0; r * r],
            height: (0..r * r).map(|i| f(i % r, i / r)).collect(),
            tile: false,
            wrap: [false; 2],
            bump: 1.0,
        };
        // Rises to the right: the normal tilts towards -X.
        let n = normals(&flat(&|x, _| x as f32 / r as f32));
        let c = n[8 * r + 8];
        assert!(c[0] < 0.0 && c[1].abs() < 1e-6 && c[2] > 0.0);
        // dH/du = 1 -> slope 0.03 at any resolution.
        assert!((-c[0] / c[2] - 0.03).abs() < 1e-5);
        // Rises towards the image top (row 0): the normal tilts towards -Y.
        let n = normals(&flat(&|_, y| 1.0 - y as f32 / r as f32));
        let c = n[8 * r + 8];
        assert!(c[1] < 0.0 && c[0].abs() < 1e-6);
        assert!((-c[1] / c[2] - 0.03).abs() < 1e-5);
    }

    /// The values of pixel `i` of a PNG file.
    fn pixel(file: &[u8], i: usize) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();
        let ch = reader.info().color_type.samples();
        buf[i * ch..(i + 1) * ch].to_vec()
    }

    #[test]
    fn maps_and_sheet() {
        let seeds = [0u32, 7, 42, 1983, 65536, 123456789, 4294967295];
        let res = [128u32, 128, 300, 128, 64, 128, 128];
        let imgs: Vec<Images> = (0..7).map(|i| synth(res[i], i as f32 / 6.0)).collect();
        let nrms: Vec<Vec<[f32; 3]>> = imgs.iter().map(normals).collect();
        let names: Vec<&str> = maps(&imgs[0]).unwrap().iter().map(|m| m.0).collect();
        assert_eq!(names, ["base", "orm", "normal"]);
        // Colour, roughness and cut-out read back from the files.
        let mut rgba = synth(32, 0.5);
        rgba.alpha = Some((0..32 * 32).map(|i| (i % 32) as f32 / 31.0).collect());
        let files = maps(&rgba).unwrap();
        let i = 5 * 32 + 9;
        let c = rgba.base[i];
        assert_eq!(pixel(&files[0].1, i), [q8(c[0]), q8(c[1]), q8(c[2]), q8(9.0 / 31.0)]);
        assert_eq!(pixel(&files[1].1, i), [255, q8(rgba.rough[i]), 0]);

        let items: Vec<(u32, &Images, &[[f32; 3]])> = (0..7)
            .map(|i| (seeds[i], &imgs[i], nrms[i].as_slice()))
            .collect();
        contact_sheet(&items).unwrap();
        contact_sheet(&[]).unwrap();

        // The top-left flank of the dome is brighter than its bottom-right flank.
        let (t, px) = lit_thumb(&imgs[0], &nrms[0]);
        let lum =
            |u: f32, v: f32| px[((v * t as f32) as usize * t + (u * t as f32) as usize) * 3 + 1];
        assert!(lum(0.22, 0.22) > lum(0.38, 0.38));
        // ... and the reverse for the dip.
        assert!(lum(0.62, 0.62) < lum(0.78, 0.78));
    }
}
