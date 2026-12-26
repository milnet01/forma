//! INV-12: the preview uses a true perspective camera, samples textures with MASK, and lights
//! metal, roughness, occlusion and normal maps.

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

/// A 1 × 1 picture of one colour, in the test's scratch folder.
fn one_colour(dir: &std::path::Path, name: &str, rgb: [u8; 3]) -> String {
    let path = dir.join(name);
    let file = std::fs::File::create(&path).expect("create map");
    let mut enc = png::Encoder::new(file, 1, 1);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("map header");
    w.write_image_data(&rgb).expect("map pixels");
    drop(w);
    path.to_str().expect("utf-8 path").to_string()
}

fn middle(png: Vec<u8>) -> [i32; 3] {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("png header");
    let mut buf = vec![0; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut buf).expect("png frame");
    px(&buf, 65, 32, 32).map(i32::from)
}

/// The middle pixel of a grey cube's side, seen square on, with these material settings and maps.
fn face_pixel(test: &str, settings: &str, maps: &[(&str, [u8; 3])], view: &str) -> [i32; 3] {
    let dir = scratch(test);
    let mut rule = json!({});
    for (slot, rgb) in maps {
        rule[*slot] = json!(one_colour(&dir, &format!("{slot}.png"), *rgb));
    }
    let script = format!(r#"a = box(1,1,1) | mat("c", color=(0.5,0.5,0.5){settings})"#);
    let set = json!({ "materials": { "c": rule } });
    let mut req = request(&script, set, dir.join("a.glb"));
    req.render = Some(dir.join("a.png"));
    req.size = 65;
    req.camera = Camera::parse(view).expect("preset");
    let (outcome, _) = run_ok(&req);
    let png = outcome.png.expect("preview requested");
    middle(png)
}

/// The middle pixel after `patch` edits the exported document, for what no script can write.
fn patched_pixel(test: &str, maps: &[(&str, [u8; 3])], patch: impl Fn(&mut serde_json::Value)) -> [i32; 3] {
    let dir = scratch(test);
    let mut rule = json!({});
    for (slot, rgb) in maps {
        rule[*slot] = json!(one_colour(&dir, &format!("{slot}.png"), *rgb));
    }
    let script = r#"a = box(1,1,1) | mat("c", color=(0.5,0.5,0.5),roughness=1)"#;
    let req = request(script, json!({ "materials": { "c": rule } }), dir.join("a.glb"));
    let (_, mut glb) = run_ok(&req);
    patch(&mut glb.json);
    let camera = Camera::parse("front").expect("preset");
    let png = sculta_texture::render::render(&glb, &camera, 65, 1.0).expect("render");
    middle(png)
}

#[test]
fn strengths_scales_and_extensions_apply() {
    let plain = patched_pixel("plain", &[], |_| {});
    let covered = [("orm", [0, 255, 0])];
    let half = patched_pixel("half", &covered, |g| g["materials"][0]["occlusionTexture"]["strength"] = json!(0.0));
    let full = patched_pixel("full", &covered, |_| {});
    assert!(half[1] == plain[1] && full[1] < plain[1] - 20, "occlusion {half:?} {full:?} {plain:?}");

    let up = [("normal", [128, 230, 200])];
    let flat = patched_pixel("flat", &up, |g| g["materials"][0]["normalTexture"]["scale"] = json!(0.0));
    let bumped = patched_pixel("bumped", &up, |_| {});
    assert!((flat[1] - plain[1]).abs() <= 1 && bumped[1] > plain[1] + 5, "normal {flat:?} {bumped:?} {plain:?}");

    let glow = |k: f64| {
        patched_pixel("glow", &[], |g| {
            g["materials"][0]["emissiveFactor"] = json!([0.1, 0.1, 0.1]);
            g["materials"][0]["extensions"]["KHR_materials_emissive_strength"] = json!({ "emissiveStrength": k });
        })
    };
    assert!(glow(4.0)[1] > glow(1.0)[1] + 20);

    let ior = |k: f64| {
        patched_pixel("ior", &[], |g| g["materials"][0]["extensions"]["KHR_materials_ior"] = json!({ "ior": k }))
    };
    assert_eq!(ior(1.5), plain);
    assert!(ior(0.0) != plain && ior(2.5) != plain);
}

#[test]
fn a_mirrored_part_is_lit_like_a_plain_one() {
    // The cube is centred, so mirroring it changes nothing but the winding.
    let plain = patched_pixel("unmirrored", &[], |_| {});
    let mirror = |g: &mut serde_json::Value| {
        for n in g["nodes"].as_array_mut().expect("nodes") {
            if n["mesh"].is_u64() {
                n["scale"] = json!([-1.0, 1.0, 1.0]);
            }
        }
    };
    assert_eq!(patched_pixel("mirrored", &[], mirror), plain);
    let bare = |g: &mut serde_json::Value| {
        mirror(g);
        let attrs = g["meshes"][0]["primitives"][0]["attributes"].as_object_mut().expect("attributes");
        attrs.remove("NORMAL");
    };
    assert_eq!(patched_pixel("mirrored_bare", &[], bare), plain);
}

#[test]
fn the_inside_of_a_double_sided_wall_is_lit_as_a_front() {
    // Seen from inside, the far wall faces the eye exactly as the front wall does from outside.
    let inside = |test: &str| {
        let dir = scratch(test);
        let req = request(
            r#"a = box(1,1,1) | mat("c", color=(0.5,0.5,0.5),roughness=1)"#,
            json!({ "materials": { "c": {} } }),
            dir.join("a.glb"),
        );
        let (_, mut glb) = run_ok(&req);
        glb.json["materials"][0]["doubleSided"] = json!(true);
        let camera = Camera::parse(r#"{"eye":[0,-0.2,0],"target":[0,1,0]}"#).expect("camera");
        let png = sculta_texture::render::render(&glb, &camera, 65, 1.0).expect("render");
        middle(png)
    };
    assert_eq!(inside("inside"), patched_pixel("outside", &[], |_| {}));
}

#[test]
fn metal_and_roughness_change_the_picture() {
    let view = |settings: &str| face_pixel("factors", settings, &[], "front");
    let plastic = view(",metallic=0,roughness=0.5");
    let metal = view(",metallic=1,roughness=0.5");
    let mirror = view(",metallic=1,roughness=0.05");
    assert!((plastic[0] - metal[0]).abs() > 8, "{plastic:?} {metal:?}");
    assert!((mirror[0] - metal[0]).abs() > 8, "{mirror:?} {metal:?}");
}

#[test]
fn orm_map_channels_multiply_the_factors_unconverted() {
    let with = |orm: [u8; 3]| face_pixel("orm", ",metallic=1,roughness=1", &[("orm", orm)], "front");
    let factors = |settings: &str| face_pixel("orm_factors", settings, &[], "front");
    // 102 / 255 is 0.4; reading the map as an sRGB colour would give 0.13.
    let close = |a: [i32; 3], b: [i32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= 1);
    let (map, want) = (with([255, 102, 255]), factors(",metallic=1,roughness=0.4"));
    assert!(close(map, want), "roughness {map:?}, want {want:?}");
    let (map, want) = (with([255, 255, 102]), factors(",metallic=0.4,roughness=1"));
    assert!(close(map, want), "metallic {map:?}, want {want:?}");
    let (open, covered) = (with([255, 255, 0]), with([0, 255, 0]));
    assert!(covered[1] < open[1] - 20, "occlusion {covered:?}, open {open:?}");
}

#[test]
fn normal_map_leans_the_light_the_right_way() {
    // Every side of the cube has its own UV direction. The main lamp is up and to the right.
    for view in ["front", "back", "left", "right"] {
        let lit = |n: [u8; 3]| face_pixel(&format!("normal_{view}"), ",roughness=1", &[("normal", n)], view)[1];
        let none = face_pixel("normal_none", ",roughness=1", &[], view)[1];
        assert!((lit([128, 128, 255]) - none).abs() <= 2, "{view}: a flat map changed the light");
        let (up, down) = (lit([128, 230, 200]), lit([128, 26, 200]));
        assert!(up > down + 20, "{view}: up {up}, down {down}");
        let (right, left) = (lit([230, 128, 200]), lit([26, 128, 200]));
        assert!(right > left + 5, "{view}: right {right}, left {left}");
    }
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
