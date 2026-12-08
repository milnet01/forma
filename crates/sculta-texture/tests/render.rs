//! INV-12: the preview uses a true perspective camera and samples textures with MASK.

mod common;

use common::*;
use sculta_texture::render::Camera;
use serde_json::json;

const SIZE: u32 = 512;

fn render_cube() -> (u32, u32, Vec<u8>) {
    // Checker on the cube; a decal whose left half is opaque green and right half clear.
    let set = json!({
        "materials": { "c": { "base": "checker_rb.png", "tile": 0.5 } },
        "decals": [{ "name": "d", "image": "half_alpha.png", "at": [0.5, 0, 0], "normal": [1, 0, 0], "up": [0, 0, 1], "size": [0.6, 0.6] }]
    });
    let dir = scratch("render");
    let mut req = request(
        r#"a = box(1,1,1) | mat("c", color=(1,1,1))"#,
        set,
        dir.join("a.glb"),
    );
    req.render = Some(dir.join("a.png"));
    req.size = SIZE;
    req.camera = Camera::Look {
        eye: [6.0, 0.0, 0.0],
        target: [0.0, 0.0, 0.0],
        fov: 40.0,
        up: [0.0, 0.0, 1.0],
    };
    let (outcome, _) = run_ok(&req);
    let png = outcome.png.expect("preview requested");
    let dec = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = dec.read_info().expect("png header");
    let mut buf = vec![0; reader.output_buffer_size().expect("size")];
    let info = reader.next_frame(&mut buf).expect("png frame");
    assert_eq!(info.color_type, png::ColorType::Rgb);
    (info.width, info.height, buf)
}

fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * w + x) * 3) as usize;
    [img[at], img[at + 1], img[at + 2]]
}

#[test]
fn near_face_width_follows_perspective() {
    let (w, h, img) = render_cube();
    let bg = px(&img, w, 0, 0);
    let row = h / 2;
    let drawn: Vec<u32> = (0..w).filter(|&x| px(&img, w, x, row) != bg).collect();
    let width = drawn.last().expect("cube visible") - drawn[0] + 1;
    // Near face 5.5 units away: 512 / (2 · 5.5 · tan 20°) ≈ 127.9 px.
    let want = f64::from(SIZE) / (2.0 * 5.5 * 20f64.to_radians().tan());
    assert!(
        (f64::from(width) - want).abs() <= 2.0,
        "width {width}, want {want:.1}"
    );
}

#[test]
fn checker_colours_and_mask_cutout_show() {
    let (w, h, img) = render_cube();
    let is_red = |c: [u8; 3]| c[0] > 120 && c[2] < 60 && c[1] < 60;
    let is_blue = |c: [u8; 3]| c[2] > 120 && c[0] < 60 && c[1] < 60;
    let is_green = |c: [u8; 3]| c[1] > 100 && c[0] < 60 && c[2] < 60;
    let all: Vec<[u8; 3]> = (0..w * h).map(|i| px(&img, w, i % w, i / w)).collect();
    assert!(all.iter().any(|&c| is_red(c)), "no red texel");
    assert!(all.iter().any(|&c| is_blue(c)), "no blue texel");
    // The decal spans ±0.3 units: about ±38 px around the centre at this distance.
    let (cx, cy) = (w / 2, h / 2);
    assert!(
        is_green(px(&img, w, cx - 20, cy)),
        "opaque half of the decal missing: {:?}",
        px(&img, w, cx - 20, cy)
    );
    // Bilinear sampling blends the 2 × 2 checker, so the cube shows red, blue or a mix.
    let clear = px(&img, w, cx + 20, cy);
    let is_checker = |c: [u8; 3]| c[1] < 60 && (c[0] > 120 || c[2] > 120);
    assert!(
        is_checker(clear),
        "cube should show through the clear half, got {clear:?}"
    );
}
