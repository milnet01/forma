//! Minimal GLB reader on serde_json::Value: node hierarchy, skins, morph defaults, materials, embedded PNG textures.
use crate::rig::Pose;
use crate::raster::{AlphaMode, Material, Prim, Texture};
use glam::{Mat3, Mat4, Vec3};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

pub struct Glb {
    pub(crate) json: Value,
    bin: Vec<u8>,
    /// Numbers decoded since [`Glb::start`].
    decoded: Cell<usize>,
    notes: RefCell<BTreeSet<&'static str>>,
}

type R<T> = Result<T, String>;

/// Most numbers decoded for one pose of a file, or for its skeleton. A few bytes can ask for the same
/// data many times over, so the file's size is no limit.
const MAX_DECODED: usize = 100_000_000;
/// Most numbers of a list the file declares but does not hold (all zeros).
const MAX_ZEROS: usize = 10_000_000;
/// Most pixels of all textures together.
const MAX_PIXELS: u64 = 1 << 27;

/// A JSON index: a non-negative whole number (glTF allows `1.0`).
pub(crate) fn idx(v: &Value) -> Option<usize> {
    match v.as_u64() {
        Some(x) => usize::try_from(x).ok(),
        None => v
            .as_f64()
            .filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 9.0e15)
            .map(|f| f as usize),
    }
}

fn u(v: &Value, k: &str) -> Option<usize> {
    v.get(k).and_then(idx)
}

/// Field `k` as an index: `None` when absent (the caller's default), an error when present but not an index.
pub(crate) fn opt_u(v: &Value, k: &str) -> R<Option<usize>> {
    v.get(k)
        .map(|x| idx(x).ok_or_else(|| format!("{k} {x} is not a non-negative integer")))
        .transpose()
}

/// A bufferView's `byteStride` (`elem` when absent): glTF allows 4 to 252, a multiple of 4.
fn stride_of(view: &Value, elem: usize) -> R<usize> {
    match opt_u(view, "byteStride")? {
        None => Ok(elem),
        Some(s) if (4..=252).contains(&s) && s % 4 == 0 => Ok(s),
        Some(s) => Err(format!(
            "byteStride {s} is not a multiple of 4 from 4 to 252"
        )),
    }
}

/// An accessor's byte offset (view start included) must be a multiple of its component size.
fn aligned(start: usize, base: usize, size: usize) -> R<()> {
    match start.checked_add(base) {
        Some(o) if o % size == 0 && base % size == 0 => Ok(()),
        _ => Err(format!(
            "accessor offset {start}+{base} is not a multiple of {size}"
        )),
    }
}

fn f32s(v: &Value, k: &str) -> Option<Vec<f32>> {
    v.get(k)?
        .as_array()?
        .iter()
        .map(|x| x.as_f64().map(|f| f as f32))
        .collect()
}

/// Checks that `count` elements of `elem` bytes, `stride` apart from `base`, lie within `len` bytes, with checked
/// arithmetic (offsets and counts come from the file) and a stride of at least one element, as glTF requires.
pub(crate) fn span(base: usize, count: usize, stride: usize, elem: usize, len: usize) -> R<()> {
    let end = match count {
        0 => Some(base),
        _ => (count - 1)
            .checked_mul(stride)
            .and_then(|x| x.checked_add(base))
            .and_then(|x| x.checked_add(elem)),
    };
    if stride < elem || end.is_none_or(|e| e > len) {
        return Err(format!(
            "accessor of {count} x {elem} bytes (stride {stride}, offset {base}) outside its {len} bytes"
        ));
    }
    Ok(())
}

/// The element count of an accessor without a bufferView (all zeros): bounded, since nothing in the file backs it.
pub(crate) fn zeros_count(count: usize, ncomp: usize) -> R<usize> {
    count
        .checked_mul(ncomp)
        .filter(|&n| n <= MAX_ZEROS)
        .ok_or_else(|| format!("accessor of {count} zero elements without a bufferView"))
}

/// A skin's `joints`, each a node index below `nodes`.
pub(crate) fn skin_joints(s: &Value, nodes: usize) -> R<Vec<usize>> {
    s["joints"]
        .as_array()
        .ok_or("skin without joints")?
        .iter()
        .map(|j| match idx(j) {
            Some(x) if x < nodes => Ok(x),
            _ => Err(format!("skin joint {j} is not a node")),
        })
        .collect()
}

/// A skin's inverse-bind matrices: identity without an accessor, else a float MAT4 per joint (none missing).
pub(crate) fn skin_ibm(g: &Glb, s: &Value, joints: usize) -> R<Vec<Mat4>> {
    let Some(a) = opt_u(s, "inverseBindMatrices")? else {
        return Ok(vec![Mat4::IDENTITY; joints]);
    };
    let (d, n) = g.read(a)?;
    if n != 16 || d.len() < joints * 16 {
        return Err(format!(
            "skin of {joints} joints has an inverseBindMatrices accessor {a} of {} values in rows of {n} (want {} in MAT4)",
            d.len(),
            joints * 16
        ));
    }
    Ok(d.chunks_exact(16)
        .map(|c| Mat4::from_cols_array(&std::array::from_fn(|i| c[i] as f32)))
        .collect())
}

pub fn parse(data: &[u8]) -> R<Glb> {
    if data.len() < 20 || &data[0..4] != b"glTF" {
        return Err("not a GLB file".into());
    }
    let rd =
        |o: usize| u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as usize;
    if rd(4) != 2 {
        return Err("only glTF 2.0 GLB is supported".into());
    }
    if rd(8) != data.len() {
        return Err(format!(
            "GLB header says {} bytes, the file has {}",
            rd(8),
            data.len()
        ));
    }
    let (mut off, mut json, mut bin) = (12, None, Vec::new());
    while off < data.len() {
        if data.len() - off < 8 {
            return Err("truncated GLB chunk header".into());
        }
        let (len, ty) = (rd(off), rd(off + 4));
        if len % 4 != 0 {
            return Err(format!("GLB chunk length {len} is not a multiple of 4"));
        }
        let end = (off + 8).checked_add(len).filter(|&e| e <= data.len());
        let body = &data[off + 8..end.ok_or("truncated GLB chunk")?];
        match ty {
            0x4E4F534A => {
                if json.is_some() || off != 12 {
                    return Err("the GLB's JSON chunk must be its first chunk, once".into());
                }
                json = Some(
                    serde_json::from_slice::<Value>(body)
                        .map_err(|e| format!("bad JSON chunk: {e}"))?,
                )
            }
            0x004E4942 if bin.is_empty() => bin = body.to_vec(),
            _ => {}
        }
        off += 8 + len;
    }
    let json = json.ok_or("no JSON chunk")?;
    for e in json["extensionsRequired"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if matches!(e, "KHR_draco_mesh_compression" | "EXT_meshopt_compression") {
            return Err(format!("unsupported extension {e}"));
        }
    }
    Ok(Glb { json, bin, decoded: Cell::new(0), notes: RefCell::default() })
}

impl Glb {
    /// What the pictures drawn so far leave out.
    pub fn notes(&self) -> Vec<&'static str> {
        self.notes.borrow().iter().copied().collect()
    }

    /// Begin a new count of what is decoded.
    pub(crate) fn start(&self) {
        self.decoded.set(0);
    }

    /// Count `n` more decoded numbers, refusing past the limit.
    pub(crate) fn charge(&self, n: usize) -> R<()> {
        self.decoded.set(self.decoded.get().saturating_add(n));
        if self.decoded.get() > MAX_DECODED {
            return Err("the file is too large, or uses the same data too often".into());
        }
        Ok(())
    }

    pub(crate) fn arr(&self, k: &str, i: usize) -> R<&Value> {
        self.json
            .get(k)
            .and_then(|a| a.get(i))
            .ok_or_else(|| format!("missing {k}[{i}]"))
    }

    /// Start and end of a bufferView inside `bin`, which also lies within buffers[0].byteLength.
    fn view_range(&self, bv: usize) -> R<(usize, usize)> {
        let v = self.arr("bufferViews", bv)?;
        if v.pointer("/extensions/EXT_meshopt_compression").is_some() {
            return Err("unsupported extension EXT_meshopt_compression".into());
        }
        let buf = self.arr("buffers", 0)?;
        if opt_u(v, "buffer")?.unwrap_or(0) != 0 || buf.get("uri").is_some() {
            return Err("external buffers are not supported".into());
        }
        let (o, l) = (
            opt_u(v, "byteOffset")?.unwrap_or(0),
            opt_u(v, "byteLength")?.ok_or("bufferView without byteLength")?,
        );
        let cap = opt_u(buf, "byteLength")?.map_or(self.bin.len(), |n| n.min(self.bin.len()));
        o.checked_add(l)
            .filter(|&e| e <= cap)
            .map(|e| (o, e))
            .ok_or_else(|| format!("bufferView {bv} outside the binary chunk or buffer 0"))
    }

    pub(crate) fn view_bytes(&self, bv: usize) -> R<&[u8]> {
        let (o, e) = self.view_range(bv)?;
        self.bin
            .get(o..e)
            .ok_or_else(|| format!("bufferView {bv} outside the binary chunk"))
    }

    /// Accessor `i` as `ty` rows of one of the component types `cts` (`norm_int`: integers must be normalized).
    fn read_as(
        &self,
        i: usize,
        what: &str,
        ty: &str,
        cts: &[usize],
        norm_int: bool,
    ) -> R<Vec<f64>> {
        let a = self.arr("accessors", i)?;
        let ct = u(a, "componentType");
        if a["type"].as_str() != Some(ty)
            || !ct.is_some_and(|c| cts.contains(&c))
            || (norm_int && ct != Some(5126) && a["normalized"].as_bool() != Some(true))
            // a normalized integer decodes to 0..1: not an index or a joint
            || (!norm_int && a["normalized"].as_bool() == Some(true))
        {
            return Err(format!(
                "{what} accessor {i} must be {ty} of component type {cts:?}{}",
                if norm_int {
                    " (integers normalized)"
                } else {
                    ""
                }
            ));
        }
        Ok(self.read(i)?.0)
    }

    /// A primitive's indices (0..n without `indices`): a scalar unsigned accessor, every index below `n`.
    pub(crate) fn indices(&self, prim: &Value, n: usize) -> R<Vec<u32>> {
        let Some(a) = opt_u(prim, "indices")? else {
            return Ok((0..n as u32).collect());
        };
        let d = self.read_as(a, "indices", "SCALAR", &[5121, 5123, 5125], false)?;
        // before the cast: a value past the vertices never reaches `as u32`
        if d.iter().any(|&x| x >= n as f64) {
            return Err("index out of range".into());
        }
        Ok(d.into_iter().map(|x| x as u32).collect())
    }

    /// JOINTS_0 and WEIGHTS_0 values (4 per vertex), one row of each per one of the `n` vertices.
    pub(crate) fn skin_attrs(&self, j: usize, w: usize, n: usize) -> R<(Vec<f64>, Vec<f64>)> {
        let jd = self.read_as(j, "JOINTS_0", "VEC4", &[5121, 5123], false)?;
        let wd = self.read_as(w, "WEIGHTS_0", "VEC4", &[5126, 5121, 5123], true)?;
        if jd.len() != n * 4 || wd.len() != n * 4 {
            return Err(format!(
                "{} JOINTS_0 and {} WEIGHTS_0 rows for {n} vertices",
                jd.len() / 4,
                wd.len() / 4
            ));
        }
        Ok((jd, wd))
    }

    /// Accessor as f64 values (normalized integers mapped to 0..1 / -1..1), plus components per element.
    pub(crate) fn read(&self, i: usize) -> R<(Vec<f64>, usize)> {
        let a = self.arr("accessors", i)?;
        if a.get("sparse").is_some() {
            return Err("sparse accessors are not supported".into());
        }
        let ncomp = match a["type"].as_str().unwrap_or("") {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" | "MAT2" => 4,
            "MAT3" => 9,
            "MAT4" => 16,
            t => return Err(format!("accessor type {t}")),
        };
        let count = u(a, "count").ok_or("accessor without count")?;
        let ct = u(a, "componentType").ok_or("accessor without componentType")?;
        let size = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(format!("componentType {ct}")),
        };
        let norm = a["normalized"].as_bool().unwrap_or(false);
        self.charge(count.saturating_mul(ncomp).saturating_add(16))?;
        let Some(bv) = opt_u(a, "bufferView")? else {
            return Ok((vec![0.0; zeros_count(count, ncomp)?], ncomp));
        };
        let (start, end) = self.view_range(bv)?;
        let bytes = &self.bin[start..end];
        let stride = stride_of(self.arr("bufferViews", bv)?, size * ncomp)?;
        let base = opt_u(a, "byteOffset")?.unwrap_or(0);
        span(base, count, stride, size * ncomp, bytes.len())
            .and_then(|()| aligned(start, base, size))
            .map_err(|e| format!("accessor {i}: {e}"))?;
        let mut out = Vec::with_capacity(count * ncomp);
        for e in 0..count {
            for c in 0..ncomp {
                let o = base + e * stride + c * size;
                let b = &bytes[o..o + size];
                out.push(match ct {
                    5120 => {
                        let v = b[0] as i8 as f64;
                        if norm {
                            (v / 127.0).max(-1.0)
                        } else {
                            v
                        }
                    }
                    5121 => b[0] as f64 / if norm { 255.0 } else { 1.0 },
                    5122 => {
                        let v = i16::from_le_bytes([b[0], b[1]]) as f64;
                        if norm {
                            (v / 32767.0).max(-1.0)
                        } else {
                            v
                        }
                    }
                    5123 => {
                        u16::from_le_bytes([b[0], b[1]]) as f64 / if norm { 65535.0 } else { 1.0 }
                    }
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                });
            }
        }
        Ok((out, ncomp))
    }

    pub(crate) fn vec3s(&self, i: usize) -> R<Vec<Vec3>> {
        let (d, n) = self.read(i)?;
        if n != 3 {
            return Err("expected VEC3 accessor".into());
        }
        Ok(d.chunks_exact(3)
            .map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32))
            .collect())
    }

    fn texture(&self, cache: &mut Textures, ti: usize) -> R<Option<Texture>> {
        let t = self.arr("textures", ti)?;
        let source = u(t, "source").ok_or("texture without source")?;
        if !cache.images.contains_key(&source) {
            let img = self.arr("images", source)?;
            let bytes = match opt_u(img, "bufferView")? {
                Some(bv) => self.view_bytes(bv)?,
                None => &[],
            };
            let image = if bytes.starts_with(b"\x89PNG") {
                Some(decode_png(bytes, &mut cache.pixels)?)
            } else {
                self.notes.borrow_mut().insert("a picture that is not a PNG inside the file");
                None
            };
            cache.images.insert(source, image);
        }
        let s = u(t, "sampler").and_then(|s| self.arr("samplers", s).ok());
        let wrap = |k| s.and_then(|s| u(s, k)).unwrap_or(10497) as u32;
        Ok(cache.images[&source].as_ref().map(|(w, h, px)| Texture {
            w: *w,
            h: *h,
            px: Arc::clone(px),
            wrap: [wrap("wrapS"), wrap("wrapT")],
        }))
    }
}

/// Width, height and RGBA bytes.
type Image = (usize, usize, Arc<[[u8; 4]]>);

/// The pictures read so far, by index; `None` for one that cannot be shown.
#[derive(Default)]
pub(crate) struct Textures {
    images: HashMap<usize, Option<Image>>,
    pixels: u64,
}

/// `pixels` counts those of every picture so far.
fn decode_png(bytes: &[u8], pixels: &mut u64) -> R<Image> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut rd = dec.read_info().map_err(|e| format!("png: {e}"))?;
    let (iw, ih) = (rd.info().width, rd.info().height);
    *pixels = pixels.saturating_add(u64::from(iw) * u64::from(ih));
    if *pixels > MAX_PIXELS {
        return Err(format!("the file's pictures hold more than {MAX_PIXELS} pixels"));
    }
    let mut buf = vec![0; rd.output_buffer_size().ok_or("png too large")?];
    let info = rd.next_frame(&mut buf).map_err(|e| format!("png: {e}"))?;
    let bytes = &buf[..info.buffer_size()];
    let px: Vec<[u8; 4]> = match info.color_type {
        png::ColorType::Rgba => bytes.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect(),
        png::ColorType::Rgb => bytes.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => bytes.chunks_exact(2).map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => bytes.iter().map(|&p| [p, p, p, 255]).collect(),
        c => return Err(format!("png color type {c:?}")),
    };
    let (w, h) = (info.width as usize, info.height as usize);
    if px.len() != w * h {
        return Err("png size mismatch".into());
    }
    Ok((w, h, px.into()))
}

/// What turns normals with a shape moved by `m`, also when it is squeezed or mirrored.
fn normal_matrix(m: Mat4) -> Mat3 {
    let m = Mat3::from_mat4(m);
    let cofactors = Mat3::from_cols(
        m.y_axis.cross(m.z_axis),
        m.z_axis.cross(m.x_axis),
        m.x_axis.cross(m.y_axis),
    );
    if m.determinant() < 0.0 { -cofactors } else { cofactors }
}

/// The primitives of every mesh node `show` picks by index, in `pose`.
pub(crate) fn load(g: &Glb, show: &dyn Fn(usize) -> bool, pose: &Pose, textures: &mut Textures) -> R<Vec<Prim>> {
    g.start();
    let nodes = g.json["nodes"].as_array().ok_or("no nodes")?;
    let world = &pose.world;
    let mut skin_cache: HashMap<usize, Vec<Mat4>> = HashMap::new();
    let mut prims = Vec::new();
    for (ni, node) in nodes.iter().enumerate() {
        let Some(mi) = u(node, "mesh").filter(|_| show(ni)) else {
            continue;
        };
        let name = node["name"].as_str().unwrap_or("");
        let mesh = g.arr("meshes", mi)?;
        let weights = &pose.weights[ni];
        let skin = match u(node, "skin") {
            Some(si) => {
                if let std::collections::hash_map::Entry::Vacant(slot) = skin_cache.entry(si) {
                    let s = g.arr("skins", si)?;
                    let joints = skin_joints(s, world.len())?;
                    g.charge(joints.len() * 16)?;
                    let ibm = skin_ibm(g, s, joints.len())?;
                    let m = joints
                        .iter()
                        .enumerate()
                        .map(|(k, &j)| {
                            world.get(j).copied().unwrap_or(Mat4::IDENTITY)
                                * ibm.get(k).copied().unwrap_or(Mat4::IDENTITY)
                        })
                        .collect();
                    slot.insert(m);
                }
                Some(&skin_cache[&si])
            }
            None => None,
        };
        for prim in mesh["primitives"]
            .as_array()
            .ok_or("mesh without primitives")?
        {
            if prim
                .pointer("/extensions/KHR_draco_mesh_compression")
                .is_some()
            {
                return Err("unsupported extension KHR_draco_mesh_compression".into());
            }
            if u(prim, "mode").unwrap_or(4) != 4 {
                return Err(format!("mesh {name}: only triangle lists are supported"));
            }
            let attr = |k: &str| u(&prim["attributes"], k);
            if attr("JOINTS_1").is_some() {
                g.notes.borrow_mut().insert("the pull of more than four bones on one point");
            }
            let mut pos = g.vec3s(attr("POSITION").ok_or("primitive without POSITION")?)?;
            let n = pos.len();
            let mut nrm = match attr("NORMAL") {
                Some(a) => g.vec3s(a)?,
                None => Vec::new(),
            };
            if !nrm.is_empty() && nrm.len() != n {
                return Err(format!(
                    "mesh {name}: {} normals for {n} positions",
                    nrm.len()
                ));
            }
            for (t, &w) in prim["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .zip(weights.iter())
            {
                if w == 0.0 {
                    continue;
                }
                if let Some(a) = u(t, "POSITION") {
                    for (p, d) in pos.iter_mut().zip(g.vec3s(a)?) {
                        *p += d * w;
                    }
                }
                if let (Some(a), false) = (u(t, "NORMAL"), nrm.is_empty()) {
                    for (p, d) in nrm.iter_mut().zip(g.vec3s(a)?) {
                        *p += d * w;
                    }
                }
            }
            let mut idx = g
                .indices(prim, n)
                .map_err(|e| format!("mesh {name}: {e}"))?;
            let mut flip = false;
            let skin_data = match (skin, attr("JOINTS_0"), attr("WEIGHTS_0")) {
                (Some(m), Some(j), Some(w)) => {
                    let (jd, wd) = g
                        .skin_attrs(j, w, n)
                        .map_err(|e| format!("mesh {name}: {e}"))?;
                    Some((m, jd, wd))
                }
                _ => None,
            };
            if let Some((mats, joints, wts)) = skin_data {
                for v in 0..n {
                    let mut acc = Mat4::ZERO;
                    let mut sum = 0.0;
                    for k in 0..4 {
                        let w = wts[v * 4 + k] as f32;
                        if w > 0.0 {
                            acc += *mats
                                .get(joints[v * 4 + k] as usize)
                                .ok_or("joint index out of range")?
                                * w;
                            sum += w;
                        }
                    }
                    if sum > 0.0 {
                        let m = acc * (1.0 / sum);
                        pos[v] = m.transform_point3(pos[v]);
                        if let Some(q) = nrm.get_mut(v) {
                            *q = normal_matrix(m) * *q;
                        }
                    } // else: unskinned vertex stays in bind space
                }
            } else {
                let w = world[ni];
                flip = w.determinant() < 0.0;
                let nm = normal_matrix(w);
                for p in pos.iter_mut() {
                    *p = w.transform_point3(*p);
                }
                for q in nrm.iter_mut() {
                    *q = nm * *q;
                }
            }
            let mut mat = match u(prim, "material") {
                Some(m) => material(g, m, textures)?,
                None => (Material::plain([1.0; 3]), 0),
            };
            let mut uv = Vec::new();
            if mat.0.tex.is_some() {
                if let Some(a) = attr(&format!("TEXCOORD_{}", mat.1)) {
                    let (d, c) = g.read(a)?;
                    if c == 2 && d.len() >= n * 2 {
                        uv = d
                            .chunks_exact(2)
                            .map(|c| [c[0] as f32, c[1] as f32])
                            .collect();
                    }
                }
                if uv.is_empty() {
                    mat.0.tex = None;
                }
            }
            let mut col = match attr("COLOR_0") {
                Some(a) => {
                    let (d, c) = g.read(a)?;
                    if (c == 3 || c == 4) && d.len() >= n * c {
                        d.chunks_exact(c)
                            .map(|v| {
                                [
                                    v[0] as f32,
                                    v[1] as f32,
                                    v[2] as f32,
                                    if c == 4 { v[3] as f32 } else { 1.0 },
                                ]
                            })
                            .collect()
                    } else {
                        Vec::new()
                    }
                }
                None => Vec::new(),
            };
            if nrm.is_empty() {
                // Without normals every face is flat, so it needs corners of its own.
                g.charge(idx.len().saturating_mul(6))?;
                idx.truncate(idx.len() / 3 * 3);
                pos = idx.iter().map(|&i| pos[i as usize]).collect();
                if !uv.is_empty() {
                    uv = idx.iter().map(|&i| uv[i as usize]).collect();
                }
                if !col.is_empty() {
                    col = idx.iter().map(|&i| col[i as usize]).collect();
                }
                let side = if flip { -1.0 } else { 1.0 };
                nrm = pos.chunks_exact(3).flat_map(|t| [(t[1] - t[0]).cross(t[2] - t[0]) * side; 3]).collect();
                idx = (0..idx.len() as u32).collect();
            }
            for q in nrm.iter_mut() {
                *q = q.normalize_or_zero();
            }
            prims.push(Prim {
                pos,
                nrm,
                uv,
                col,
                idx,
                mat: mat.0,
                flip,
            });
        }
    }
    Ok(prims)
}

fn material(
    g: &Glb,
    mi: usize,
    tex_cache: &mut Textures,
) -> R<(Material, usize)> {
    let m = g.arr("materials", mi)?;
    let pbr = &m["pbrMetallicRoughness"];
    let f = f32s(pbr, "baseColorFactor")
        .filter(|v| v.len() == 4)
        .unwrap_or(vec![1.0; 4]);
    let mut em = f32s(m, "emissiveFactor")
        .filter(|v| v.len() == 3)
        .unwrap_or(vec![0.0; 3]);
    let strength = m
        .pointer("/extensions/KHR_materials_emissive_strength/emissiveStrength")
        .and_then(Value::as_f64)
        .unwrap_or(1.0) as f32;
    em.iter_mut().for_each(|x| *x *= strength);
    let alpha = match m["alphaMode"].as_str().unwrap_or("OPAQUE") {
        "BLEND" => AlphaMode::Blend,
        "MASK" => AlphaMode::Mask(m["alphaCutoff"].as_f64().unwrap_or(0.5) as f32),
        _ => AlphaMode::Opaque,
    };
    let (mut tex, mut tc) = (None, 0);
    if let Some(bt) = pbr.get("baseColorTexture") {
        tex = g.texture(
            tex_cache,
            u(bt, "index").ok_or("baseColorTexture without index")?,
        )?;
        tc = u(bt, "texCoord").unwrap_or(0);
        if bt.pointer("/extensions/KHR_texture_transform").is_some() {
            g.notes.borrow_mut().insert("the shift, turn or size given to a picture");
        }
    }
    Ok((
        Material {
            base: [f[0], f[1], f[2], f[3]],
            tex,
            emissive: [em[0], em[1], em[2]],
            alpha,
            double_sided: m["doubleSided"].as_bool().unwrap_or(false),
        },
        tc,
    ))
}

#[cfg(test)]
mod tests {
    use super::span;

    #[test]
    fn span_bounds() {
        assert!(span(0, 3, 12, 12, 36).is_ok()); // exactly fills
        assert!(span(4, 3, 12, 12, 36).is_err()); // one byte past
        assert!(span(0, 0, 12, 12, 0).is_ok()); // empty accessor
        assert!(span(0, 2, 8, 12, 64).is_err()); // stride under one element
        assert!(span(usize::MAX - 4, 2, 12, 12, 64).is_err()); // offset overflow
        assert!(span(0, usize::MAX, 64, 64, 1 << 20).is_err()); // count overflow
    }
}
