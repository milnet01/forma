//! Textured perspective preview (spec §4.6). Renders the patched `.glb` itself, so the
//! picture shows exactly what was exported: base colour, normal, ORM and emissive maps, the
//! metallic and roughness factors, `MASK` cut-outs and decals. `shading` lights it.

use crate::glb::{
    add, compute_tangents, cross, dot, list, normalize, scale, sub, Glb, WRAP_CLAMP, WRAP_REPEAT,
};
use crate::shading::{shade, tone_map, Surface};
use serde_json::Value;

/// Largest picture the preview will decode, per side (spec §4.7).
pub const MAX_DECODED_SIDE: u32 = 8192;
/// Preview size range in pixels (spec §4.4).
pub const SIZE_RANGE: (u32, u32) = (16, 4096);

/// glTF's value for a material that gives none.
const DEFAULT_IOR: f64 = 1.5;
const BACKGROUND: [u8; 3] = [40, 44, 52];
const WRAP_MIRROR: u64 = 33648;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Camera {
    /// Auto-framed from one of `PRESETS`.
    Preset(&'static Preset),
    /// Model units, Z-up. `fov` is vertical, in degrees.
    Look {
        eye: [f64; 3],
        target: [f64; 3],
        fov: f64,
        up: [f64; 3],
    },
}

impl Default for Camera {
    fn default() -> Self {
        Camera::Preset(&PRESETS[0])
    }
}

/// A named view: the direction from the model towards the eye, and the up vector, in model
/// coordinates (Z-up).
#[derive(Debug, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    toward_eye: [f64; 3],
    up: [f64; 3],
}

/// The first entry is the default.
pub const PRESETS: [Preset; 6] = [
    Preset {
        name: "iso",
        toward_eye: [1.0, -1.0, 0.8],
        up: [0.0, 0.0, 1.0],
    },
    Preset {
        name: "front",
        toward_eye: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    },
    Preset {
        name: "back",
        toward_eye: [0.0, 1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    },
    Preset {
        name: "left",
        toward_eye: [-1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    },
    Preset {
        name: "right",
        toward_eye: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    },
    Preset {
        name: "top",
        toward_eye: [0.0, 0.0, 1.0],
        up: [0.0, 1.0, 0.0],
    },
];
/// Vertical field of view for presets, and for a JSON camera that gives none.
const DEFAULT_FOV: f64 = 40.0;

impl Camera {
    /// A preset name, or the JSON `{"eye":[..],"target":[..],"fov":40,"up":[0,0,1]}`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.starts_with('{') {
            let v: Value = serde_json::from_str(s).map_err(|e| format!("camera: bad JSON: {e}"))?;
            return Self::from_value(&v);
        }
        PRESETS
            .iter()
            .find(|p| p.name == s)
            .map(Camera::Preset)
            .ok_or_else(|| {
                let names: Vec<&str> = PRESETS.iter().map(|p| p.name).collect();
                format!(
                    "camera '{s}': use one of {} or a JSON eye/target",
                    names.join(", ")
                )
            })
    }

    pub fn from_value(v: &Value) -> Result<Self, String> {
        if let Some(s) = v.as_str() {
            return Self::parse(s);
        }
        let vec3 = |key: &str, default: Option<[f64; 3]>| -> Result<[f64; 3], String> {
            match v.get(key) {
                None => default.ok_or_else(|| format!("camera: '{key}' is required")),
                Some(x) => serde_json::from_value::<[f64; 3]>(x.clone())
                    .ok()
                    .filter(|a| a.iter().all(|c| c.is_finite()))
                    .ok_or_else(|| format!("camera: '{key}' must be three numbers")),
            }
        };
        let fov = v
            .get("fov")
            .map_or(Some(DEFAULT_FOV), Value::as_f64)
            .unwrap_or(f64::NAN);
        if !(fov > 1.0 && fov < 170.0) {
            return Err("camera: fov must be between 1 and 170 degrees".into());
        }
        let cam = Camera::Look {
            eye: vec3("eye", None)?,
            target: vec3("target", None)?,
            fov,
            up: vec3("up", Some([0.0, 0.0, 1.0]))?,
        };
        if let Camera::Look {
            eye, target, up, ..
        } = cam
        {
            let f = normalize(sub(target, eye)).ok_or("camera: eye and target must differ")?;
            normalize(cross(f, up))
                .ok_or("camera: up must not be parallel to the view direction")?;
        }
        Ok(cam)
    }
}

/// Model frame (units, Z-up) to export frame (metres, Y-up), as core converts `POSITION`.
fn to_export(v: [f64; 3], k: f64) -> [f64; 3] {
    [v[0] * k, v[2] * k, -v[1] * k]
}

#[derive(Clone, Copy)]
struct Vtx {
    p: [f64; 3],
    n: [f64; 3],
    /// Directions a normal map's red and green channels lean towards; zero without such a map.
    lean: [[f64; 3]; 2],
    uv: [f64; 2],
}

struct Tri {
    v: [Vtx; 3],
    mat: Option<usize>,
    /// The node's transform mirrors, which swaps which side is the front.
    mirrored: bool,
}

struct Image {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

struct TexRef {
    image: usize,
    wrap: [u64; 2],
}

struct Shade {
    base: [f64; 4],
    base_tex: Option<TexRef>,
    emissive: [f64; 3],
    emissive_tex: Option<TexRef>,
    metallic: f64,
    roughness: f64,
    /// Green is roughness, blue is metallic.
    metal_rough_tex: Option<TexRef>,
    /// Red is occlusion.
    occlusion_tex: Option<TexRef>,
    occlusion_strength: f64,
    normal_tex: Option<TexRef>,
    normal_scale: f64,
    ior: f64,
    mask: Option<f64>,
    double_sided: bool,
}

/// Render the model to an RGB PNG of `size` × `size` pixels.
pub fn render(
    glb: &Glb,
    camera: &Camera,
    size: u32,
    meters_per_unit: f64,
) -> Result<Vec<u8>, String> {
    let size = size.clamp(SIZE_RANGE.0, SIZE_RANGE.1);
    let tris = collect_triangles(glb)?;
    let (images, image_of) = decode_images(glb)?;
    let shades: Vec<Shade> = list(&glb.json, "materials")
        .iter()
        .map(|m| shade_of(glb, m, &image_of))
        .collect();
    let view = View::new(camera, &tris, meters_per_unit)?;
    let mut target = Target::new(size);
    for tri in &tris {
        let shade = tri.mat.and_then(|m| shades.get(m));
        target.draw(&view, tri, shade, &images);
    }
    target.encode()
}

fn collect_triangles(glb: &Glb) -> Result<Vec<Tri>, String> {
    let scene = glb.json["scene"].as_u64().unwrap_or(0) as usize;
    let mut tris = Vec::new();
    let mut stack: Vec<(usize, Mat4)> = list(&glb.json["scenes"][scene], "nodes")
        .iter()
        .filter_map(Value::as_u64)
        .map(|n| (n as usize, Mat4::IDENTITY))
        .collect();
    let mut visited = 0usize;
    while let Some((ni, parent)) = stack.pop() {
        visited += 1;
        if visited > 1_000_000 {
            return Err("glb: node graph is too large or cyclic".into());
        }
        let node = &glb.json["nodes"][ni];
        if node
            .get("extensions")
            .and_then(|e| e.get("EXT_mesh_gpu_instancing"))
            .is_some()
        {
            return Err("preview: EXT_mesh_gpu_instancing nodes are not supported".into());
        }
        let m = parent.mul(&Mat4::of_node(node));
        for c in list(node, "children").iter().filter_map(Value::as_u64) {
            stack.push((c as usize, m));
        }
        let Some(mesh) = node["mesh"].as_u64() else {
            continue;
        };
        let nm = m.normal_matrix();
        let mirrored = m.det3() < 0.0;
        for prim in list(&glb.json["meshes"][mesh as usize], "primitives") {
            if prim["mode"].as_u64().unwrap_or(4) != 4 {
                continue;
            }
            let acc = |k: &str| prim["attributes"][k].as_u64().map(|v| v as usize);
            let Some(pos_acc) = acc("POSITION") else {
                continue;
            };
            let pos = glb.read_floats(pos_acc, 3)?;
            let count = pos.len() / 3;
            let nrm = acc("NORMAL").map(|a| glb.read_floats(a, 3)).transpose()?;
            let uv = acc("TEXCOORD_0")
                .map(|a| glb.read_floats(a, 2))
                .transpose()?;
            let idx = match prim["indices"].as_u64() {
                Some(a) => glb.read_indices(a as usize)?,
                None => (0..count as u32).collect(),
            };
            let counts = [nrm.as_ref().map(|n| n.len() / 3), uv.as_ref().map(|t| t.len() / 2)];
            if counts.iter().flatten().any(|&n| n < count) {
                return Err("glb: NORMAL or TEXCOORD_0 has fewer entries than POSITION".into());
            }
            let normal_mapped = prim["material"]
                .as_u64()
                .is_some_and(|x| glb.json["materials"][x as usize]["normalTexture"].is_object());
            let tangents = match (acc("TANGENT"), &nrm, &uv) {
                (Some(a), _, _) if normal_mapped => Some(glb.read_floats(a, 4)?),
                (None, Some(n), Some(t)) if normal_mapped => Some(compute_tangents(&pos, n, t, &idx)),
                _ => None,
            };
            if tangents.as_ref().is_some_and(|t| t.len() / 4 < count) {
                return Err("glb: TANGENT has fewer entries than POSITION".into());
            }
            let vtx = |i: usize| -> Vtx {
                let p = [
                    f64::from(pos[3 * i]),
                    f64::from(pos[3 * i + 1]),
                    f64::from(pos[3 * i + 2]),
                ];
                let n = nrm.as_ref().map_or([0.0; 3], |n| {
                    [
                        f64::from(n[3 * i]),
                        f64::from(n[3 * i + 1]),
                        f64::from(n[3 * i + 2]),
                    ]
                });
                let t = uv
                    .as_ref()
                    .map_or([0.0; 2], |t| [f64::from(t[2 * i]), f64::from(t[2 * i + 1])]);
                let lean = tangents.as_ref().map_or([[0.0; 3]; 2], |t| {
                    let along = [
                        f64::from(t[4 * i]),
                        f64::from(t[4 * i + 1]),
                        f64::from(t[4 * i + 2]),
                    ];
                    let across = scale(cross(n, along), f64::from(t[4 * i + 3]));
                    [along, across].map(|d| normalize(m.dir(d)).unwrap_or([0.0; 3]))
                });
                Vtx {
                    lean,
                    p: m.point(p),
                    n: normalize(nm.dir(n)).unwrap_or([0.0; 3]),
                    uv: t,
                }
            };
            for t in idx.chunks_exact(3) {
                if t.iter().any(|&i| i as usize >= count) {
                    return Err("glb: an index points past its vertices".into());
                }
                let mut v = [vtx(t[0] as usize), vtx(t[1] as usize), vtx(t[2] as usize)];
                if nrm.is_none() {
                    let wound = cross(sub(v[1].p, v[0].p), sub(v[2].p, v[0].p));
                    let outward = scale(wound, if mirrored { -1.0 } else { 1.0 });
                    let face = normalize(outward).unwrap_or([0.0; 3]);
                    for x in &mut v {
                        x.n = face;
                    }
                }
                tris.push(Tri {
                    v,
                    mat: prim["material"].as_u64().map(|x| x as usize),
                    mirrored,
                });
            }
        }
    }
    Ok(tris)
}

/// Decode only the images a material slot uses, each once.
fn decode_images(glb: &Glb) -> Result<(Vec<Image>, Vec<Option<usize>>), String> {
    let n_images = list(&glb.json, "images").len();
    let mut used = vec![false; n_images];
    for m in list(&glb.json, "materials") {
        for slot in [
            &m["pbrMetallicRoughness"]["baseColorTexture"],
            &m["pbrMetallicRoughness"]["metallicRoughnessTexture"],
            &m["occlusionTexture"],
            &m["normalTexture"],
            &m["emissiveTexture"],
        ] {
            if let Some(src) = slot["index"]
                .as_u64()
                .and_then(|t| glb.json["textures"][t as usize]["source"].as_u64())
            {
                if let Some(u) = used.get_mut(src as usize) {
                    *u = true;
                }
            }
        }
    }
    let mut images = Vec::new();
    let mut image_of = vec![None; n_images];
    for (i, img) in list(&glb.json, "images").iter().enumerate() {
        if !used[i] {
            continue;
        }
        let view = img["bufferView"]
            .as_u64()
            .ok_or_else(|| format!("glb: image {i} has no bufferView"))?;
        let bytes = glb.view_bytes(view as usize)?;
        let decoded = match img["mimeType"].as_str() {
            Some("image/png") => decode_png(bytes),
            Some("image/jpeg") => decode_jpeg(bytes),
            other => Err(format!("unsupported image type {other:?}")),
        }
        .map_err(|e| format!("preview: image {i}: {e}"))?;
        image_of[i] = Some(images.len());
        images.push(decoded);
    }
    Ok((images, image_of))
}

fn check_side(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 {
        return Err(format!("{w}x{h} has no pixels"));
    }
    if w > MAX_DECODED_SIDE || h > MAX_DECODED_SIDE {
        return Err(format!(
            "{w}x{h} is over the {MAX_DECODED_SIDE}x{MAX_DECODED_SIDE} preview limit"
        ));
    }
    Ok(())
}

fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let limits = png::Limits {
        bytes: (MAX_DECODED_SIDE as usize).pow(2) * 8,
    };
    let mut dec = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), limits);
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let (w, h) = (reader.info().width, reader.info().height);
    check_side(w, h)?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => px
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    Ok(Image { w, h, rgba })
}

fn decode_jpeg(bytes: &[u8]) -> Result<Image, String> {
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;
    let side = MAX_DECODED_SIDE as usize;
    let opts = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(side)
        .set_max_height(side);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(bytes), opts);
    dec.decode_headers().map_err(|e| format!("{e:?}"))?;
    let info = dec.info().ok_or("JPEG headers missing")?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    check_side(w, h)?;
    let rgba = dec.decode().map_err(|e| format!("{e:?}"))?;
    if rgba.len() != (w * h * 4) as usize {
        return Err("JPEG decoded to an unexpected size".into());
    }
    Ok(Image { w, h, rgba })
}

fn shade_of(glb: &Glb, m: &Value, image_of: &[Option<usize>]) -> Shade {
    let tex_ref = |slot: &Value| -> Option<TexRef> {
        let t = &glb.json["textures"][slot["index"].as_u64()? as usize];
        let image = (*image_of.get(t["source"].as_u64()? as usize)?)?;
        let s = &glb.json["samplers"][t["sampler"].as_u64().unwrap_or(u64::MAX) as usize];
        let wrap = [
            s["wrapS"].as_u64().unwrap_or(WRAP_REPEAT),
            s["wrapT"].as_u64().unwrap_or(WRAP_REPEAT),
        ];
        Some(TexRef { image, wrap })
    };
    let pbr = &m["pbrMetallicRoughness"];
    let f = |v: &Value, i: usize, d: f64| v[i].as_f64().unwrap_or(d);
    let bc = &pbr["baseColorFactor"];
    let em = &m["emissiveFactor"];
    let mask =
        (m["alphaMode"].as_str() == Some("MASK")).then(|| m["alphaCutoff"].as_f64().unwrap_or(0.5));
    let ext = &m["extensions"];
    let glow = ext["KHR_materials_emissive_strength"]["emissiveStrength"]
        .as_f64()
        .unwrap_or(1.0);
    Shade {
        base: [f(bc, 0, 1.0), f(bc, 1, 1.0), f(bc, 2, 1.0), f(bc, 3, 1.0)],
        base_tex: tex_ref(&pbr["baseColorTexture"]),
        emissive: [0, 1, 2].map(|k| f(em, k, 0.0) * glow),
        emissive_tex: tex_ref(&m["emissiveTexture"]),
        metallic: pbr["metallicFactor"].as_f64().unwrap_or(1.0),
        roughness: pbr["roughnessFactor"].as_f64().unwrap_or(1.0),
        metal_rough_tex: tex_ref(&pbr["metallicRoughnessTexture"]),
        occlusion_tex: tex_ref(&m["occlusionTexture"]),
        occlusion_strength: m["occlusionTexture"]["strength"].as_f64().unwrap_or(1.0),
        normal_tex: tex_ref(&m["normalTexture"]),
        normal_scale: m["normalTexture"]["scale"].as_f64().unwrap_or(1.0),
        ior: ext["KHR_materials_ior"]["ior"]
            .as_f64()
            // 0 is glTF's code for a surface that reflects everything.
            .filter(|&x| x >= 1.0 || x == 0.0)
            .unwrap_or(DEFAULT_IOR),
        mask,
        double_sided: m["doubleSided"].as_bool().unwrap_or(false),
    }
}

/// Camera basis in the export frame. View space: x right, y up, z forward (depth).
struct View {
    eye: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    fwd: [f64; 3],
    tan_half: f64,
    near: f64,
}

impl View {
    fn new(camera: &Camera, tris: &[Tri], k: f64) -> Result<Self, String> {
        let (eye, target, fov, up) = match *camera {
            Camera::Look {
                eye,
                target,
                fov,
                up,
            } => (
                to_export(eye, k),
                to_export(target, k),
                fov,
                to_export(up, 1.0),
            ),
            Camera::Preset(preset) => {
                let (center, radius) = bounds(tris);
                let dir = normalize(to_export(preset.toward_eye, 1.0)).unwrap_or([0.0, 0.0, 1.0]);
                // Far enough that the bounding sphere fits the view, with 5% margin.
                let dist = radius / (DEFAULT_FOV.to_radians() / 2.0).sin() * 1.05;
                (
                    add(center, scale(dir, dist)),
                    center,
                    DEFAULT_FOV,
                    to_export(preset.up, 1.0),
                )
            }
        };
        let fwd = normalize(sub(target, eye)).ok_or("camera: eye and target must differ")?;
        let right = normalize(cross(fwd, up))
            .ok_or("camera: up must not be parallel to the view direction")?;
        let up = cross(right, fwd);
        let (_, radius) = bounds(tris);
        Ok(Self {
            eye,
            right,
            up,
            fwd,
            tan_half: (fov.to_radians() / 2.0).tan(),
            near: (radius * 1e-4).max(1e-9),
        })
    }

    fn to_view(&self, p: [f64; 3]) -> [f64; 3] {
        let d = sub(p, self.eye);
        [dot(d, self.right), dot(d, self.up), dot(d, self.fwd)]
    }

    fn dir_to_view(&self, n: [f64; 3]) -> [f64; 3] {
        [dot(n, self.right), dot(n, self.up), dot(n, self.fwd)]
    }
}

fn bounds(tris: &[Tri]) -> ([f64; 3], f64) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for v in tris.iter().flat_map(|t| t.v.iter()) {
        for k in 0..3 {
            lo[k] = lo[k].min(v.p[k]);
            hi[k] = hi[k].max(v.p[k]);
        }
    }
    if !lo[0].is_finite() {
        return ([0.0; 3], 1.0);
    }
    let center = scale(add(lo, hi), 0.5);
    let radius = (dot(sub(hi, lo), sub(hi, lo)).sqrt() / 2.0).max(1e-6);
    (center, radius)
}

/// A clipped vertex in view space.
#[derive(Clone, Copy)]
struct Clip {
    p: [f64; 3],
    n: [f64; 3],
    lean: [[f64; 3]; 2],
    uv: [f64; 2],
}

fn lerp_clip(a: &Clip, b: &Clip, t: f64) -> Clip {
    let l = |x: f64, y: f64| x + (y - x) * t;
    let l3 = |x: [f64; 3], y: [f64; 3]| [l(x[0], y[0]), l(x[1], y[1]), l(x[2], y[2])];
    Clip {
        p: l3(a.p, b.p),
        n: l3(a.n, b.n),
        lean: [l3(a.lean[0], b.lean[0]), l3(a.lean[1], b.lean[1])],
        uv: [l(a.uv[0], b.uv[0]), l(a.uv[1], b.uv[1])],
    }
}

/// Keep the part of the polygon in front of the near plane.
fn clip_near(poly: &[Clip], near: f64) -> Vec<Clip> {
    let mut out = Vec::with_capacity(4);
    for i in 0..poly.len() {
        let a = &poly[i];
        let b = &poly[(i + 1) % poly.len()];
        let (ina, inb) = (a.p[2] >= near, b.p[2] >= near);
        if ina {
            out.push(*a);
        }
        if ina != inb {
            out.push(lerp_clip(a, b, (near - a.p[2]) / (b.p[2] - a.p[2])));
        }
    }
    out
}

struct Target {
    size: u32,
    rgb: Vec<u8>,
    /// 1/depth of the nearest surface so far; 0 is "nothing drawn".
    inv_z: Vec<f64>,
}

impl Target {
    fn new(size: u32) -> Self {
        let n = (size * size) as usize;
        Self {
            size,
            rgb: BACKGROUND.repeat(n),
            inv_z: vec![0.0; n],
        }
    }

    fn draw(&mut self, view: &View, tri: &Tri, shade: Option<&Shade>, images: &[Image]) {
        let poly: Vec<Clip> = tri
            .v
            .iter()
            .map(|v| Clip {
                p: view.to_view(v.p),
                n: view.dir_to_view(v.n),
                lean: v.lean.map(|d| view.dir_to_view(d)),
                uv: v.uv,
            })
            .collect();
        let poly = clip_near(&poly, view.near);
        for i in 1..poly.len().saturating_sub(1) {
            self.raster(
                view,
                [&poly[0], &poly[i], &poly[i + 1]],
                tri.mirrored,
                shade,
                images,
            );
        }
    }

    fn raster(
        &mut self,
        view: &View,
        v: [&Clip; 3],
        mirrored: bool,
        shade: Option<&Shade>,
        images: &[Image],
    ) {
        let half = f64::from(self.size) / 2.0;
        let scr = v.map(|c| {
            let x = c.p[0] / c.p[2] / view.tan_half;
            let y = c.p[1] / c.p[2] / view.tan_half;
            [(x + 1.0) * half, (1.0 - y) * half]
        });
        let edge = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let area = edge(scr[0], scr[1], scr[2]);
        if area.abs() < 1e-12 {
            return;
        }
        // Counter-clockwise in glTF is the front; the screen's y runs down, which flips it.
        let front = (area < 0.0) != mirrored;
        let double_sided = shade.is_some_and(|s| s.double_sided);
        if !front && !double_sided {
            return;
        }
        let lo_x = scr
            .iter()
            .map(|p| p[0])
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as u32;
        let hi_x = scr
            .iter()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(f64::from(self.size)) as u32;
        let lo_y = scr
            .iter()
            .map(|p| p[1])
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as u32;
        let hi_y = scr
            .iter()
            .map(|p| p[1])
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(f64::from(self.size)) as u32;
        let iz = v.map(|c| 1.0 / c.p[2]);
        for py in lo_y..hi_y {
            for px in lo_x..hi_x {
                let p = [f64::from(px) + 0.5, f64::from(py) + 0.5];
                let w = [
                    edge(scr[1], scr[2], p) / area,
                    edge(scr[2], scr[0], p) / area,
                    edge(scr[0], scr[1], p) / area,
                ];
                if w.iter().any(|&x| x < 0.0) {
                    continue;
                }
                let denom = w[0] * iz[0] + w[1] * iz[1] + w[2] * iz[2];
                let idx = (py * self.size + px) as usize;
                if denom <= self.inv_z[idx] {
                    continue;
                }
                let pc = [
                    w[0] * iz[0] / denom,
                    w[1] * iz[1] / denom,
                    w[2] * iz[2] / denom,
                ];
                let uv = [
                    pc[0] * v[0].uv[0] + pc[1] * v[1].uv[0] + pc[2] * v[2].uv[0],
                    pc[0] * v[0].uv[1] + pc[1] * v[1].uv[1] + pc[2] * v[2].uv[1],
                ];
                let Some(color) = shade_pixel(v, pc, uv, front, shade, images) else {
                    continue;
                };
                self.inv_z[idx] = denom;
                self.rgb[idx * 3..idx * 3 + 3].copy_from_slice(&color);
            }
        }
    }

    fn encode(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.size, self.size);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().map_err(|e| e.to_string())?;
            w.write_image_data(&self.rgb).map_err(|e| e.to_string())?;
            w.finish().map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

/// Lit colour of one pixel, or `None` where a `MASK` cut-out discards it.
fn shade_pixel(
    v: [&Clip; 3],
    pc: [f64; 3],
    uv: [f64; 2],
    front: bool,
    material: Option<&Shade>,
    images: &[Image],
) -> Option<[u8; 3]> {
    let default = Shade {
        base: [0.8, 0.8, 0.8, 1.0],
        base_tex: None,
        emissive: [0.0; 3],
        emissive_tex: None,
        metallic: 0.0,
        roughness: 0.65,
        metal_rough_tex: None,
        occlusion_tex: None,
        occlusion_strength: 1.0,
        normal_tex: None,
        normal_scale: 1.0,
        ior: DEFAULT_IOR,
        mask: None,
        double_sided: false,
    };
    let s = material.unwrap_or(&default);
    let color_map = |t: &TexRef| sample(&images[t.image], uv, t.wrap, srgb8_to_linear);
    let data_map = |t: &TexRef| sample(&images[t.image], uv, t.wrap, |c| f64::from(c) / 255.0);
    let mut base = s.base;
    if let Some(t) = &s.base_tex {
        let texel = color_map(t);
        for k in 0..4 {
            base[k] *= texel[k];
        }
    }
    if s.mask.is_some_and(|cut| base[3] < cut) {
        return None;
    }
    let mut emissive = s.emissive;
    if let Some(t) = &s.emissive_tex {
        let texel = color_map(t);
        for k in 0..3 {
            emissive[k] *= texel[k];
        }
    }
    let (mut metallic, mut roughness) = (s.metallic, s.roughness);
    if let Some(t) = &s.metal_rough_tex {
        let texel = data_map(t);
        roughness *= texel[1];
        metallic *= texel[2];
    }
    let occlusion = s.occlusion_tex.as_ref().map_or(1.0, |t| {
        1.0 + s.occlusion_strength * (data_map(t)[0] - 1.0)
    });
    let blend = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        [0, 1, 2].map(|k| pc[0] * a[k] + pc[1] * b[k] + pc[2] * c[k])
    };
    let to_eye = normalize(blend(v[0].p, v[1].p, v[2].p)).map_or([0.0, 0.0, -1.0], |d| scale(d, -1.0));
    let mut n = normalize(blend(v[0].n, v[1].n, v[2].n)).unwrap_or(to_eye);
    if let Some(t) = &s.normal_tex {
        let texel = data_map(t);
        let lean = |axis: usize| {
            let along = blend(v[0].lean[axis], v[1].lean[axis], v[2].lean[axis]);
            scale(along, (2.0 * texel[axis] - 1.0) * s.normal_scale)
        };
        let bumped = add(add(lean(0), lean(1)), scale(n, 2.0 * texel[2] - 1.0));
        n = normalize(bumped).unwrap_or(n);
    }
    if !front {
        n = scale(n, -1.0);
    }
    let surface = Surface {
        base: [base[0], base[1], base[2]],
        metallic,
        roughness,
        occlusion,
        ior: s.ior,
        emissive,
    };
    Some(shade(&surface, n, to_eye).map(|c| linear_to_srgb8(tone_map(c))))
}

/// Bilinear sample honouring the sampler's wrap modes. `decode` turns a stored red, green or
/// blue byte into the number to blend: a colour is stored as sRGB, other data as it is.
fn sample(img: &Image, uv: [f64; 2], wrap: [u64; 2], decode: impl Fn(u8) -> f64) -> [f64; 4] {
    let x = uv[0] * f64::from(img.w) - 0.5;
    let y = uv[1] * f64::from(img.h) - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let texel = |ix: i64, iy: i64| -> [f64; 4] {
        let tx = wrap_index(ix, i64::from(img.w), wrap[0]);
        let ty = wrap_index(iy, i64::from(img.h), wrap[1]);
        let at = ((ty * i64::from(img.w) + tx) * 4) as usize;
        let c = &img.rgba[at..at + 4];
        [
            decode(c[0]),
            decode(c[1]),
            decode(c[2]),
            f64::from(c[3]) / 255.0,
        ]
    };
    let (ix, iy) = (x0 as i64, y0 as i64);
    let (a, b, c, d) = (
        texel(ix, iy),
        texel(ix + 1, iy),
        texel(ix, iy + 1),
        texel(ix + 1, iy + 1),
    );
    [0, 1, 2, 3].map(|k| {
        let top = a[k] + (b[k] - a[k]) * fx;
        let bottom = c[k] + (d[k] - c[k]) * fx;
        top + (bottom - top) * fy
    })
}

fn wrap_index(i: i64, n: i64, mode: u64) -> i64 {
    match mode {
        WRAP_CLAMP => i.clamp(0, n - 1),
        WRAP_MIRROR => {
            let m = i.rem_euclid(2 * n);
            if m >= n {
                2 * n - 1 - m
            } else {
                m
            }
        }
        _ => i.rem_euclid(n),
    }
}

fn srgb8_to_linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb8(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// Row-major 4×4 affine transform.
#[derive(Clone, Copy)]
struct Mat4([[f64; 4]; 4]);

impl Mat4 {
    const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    fn of_node(node: &Value) -> Self {
        if let Some(m) = node["matrix"].as_array().filter(|m| m.len() == 16) {
            let mut out = [[0.0; 4]; 4];
            for (i, v) in m.iter().enumerate() {
                // glTF stores the matrix column by column.
                out[i % 4][i / 4] = v.as_f64().unwrap_or(0.0);
            }
            return Self(out);
        }
        let f = |key: &str, i: usize, d: f64| node[key][i].as_f64().unwrap_or(d);
        let t = [
            f("translation", 0, 0.0),
            f("translation", 1, 0.0),
            f("translation", 2, 0.0),
        ];
        let [x, y, z, w] = [
            f("rotation", 0, 0.0),
            f("rotation", 1, 0.0),
            f("rotation", 2, 0.0),
            f("rotation", 3, 1.0),
        ];
        let s = [f("scale", 0, 1.0), f("scale", 1, 1.0), f("scale", 2, 1.0)];
        let r = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        let mut out = Self::IDENTITY.0;
        for row in 0..3 {
            for col in 0..3 {
                out[row][col] = r[row][col] * s[col];
            }
            out[row][3] = t[row];
        }
        Self(out)
    }

    fn mul(&self, o: &Self) -> Self {
        let mut out = [[0.0; 4]; 4];
        for (r, row) in out.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[r][k] * o.0[k][c]).sum();
            }
        }
        Self(out)
    }

    fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let m = &self.0;
        [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    fn dir(&self, d: [f64; 3]) -> [f64; 3] {
        let m = &self.0;
        [0, 1, 2].map(|r| m[r][0] * d[0] + m[r][1] * d[1] + m[r][2] * d[2])
    }

    fn det3(&self) -> f64 {
        let m = &self.0;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    /// Cofactor matrix of the upper 3×3: the inverse transpose up to a positive scale,
    /// once multiplied by the determinant's sign. Normals are renormalised after use.
    fn normal_matrix(&self) -> Self {
        let m = &self.0;
        let c = |r0: usize, r1: usize, c0: usize, c1: usize| {
            m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
        };
        let sign = if self.det3() < 0.0 { -1.0 } else { 1.0 };
        let mut out = Self::IDENTITY.0;
        out[0][0] = sign * c(1, 2, 1, 2);
        out[0][1] = -sign * c(1, 2, 0, 2);
        out[0][2] = sign * c(1, 2, 0, 1);
        out[1][0] = -sign * c(0, 2, 1, 2);
        out[1][1] = sign * c(0, 2, 0, 2);
        out[1][2] = -sign * c(0, 2, 0, 1);
        out[2][0] = sign * c(0, 1, 1, 2);
        out[2][1] = -sign * c(0, 1, 0, 2);
        out[2][2] = sign * c(0, 1, 0, 1);
        Self(out)
    }
}
