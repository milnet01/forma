//! Read core's `.glb` and add what core cannot express: embedded images, samplers,
//! texture slots, `MASK`, `TANGENT` accessors and decal nodes (spec §4.2, §4.3).
//!
//! The container is read generically (JSON chunk, then an optional BIN chunk, by type),
//! so a change in core's accessor order does not break the patch; an unknown layout fails.

use crate::sniff::ImageStore;
use crate::texset::{Decal, MapSlot, TextureSet};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const GLB_MAGIC: u32 = 0x4654_6C67;
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;

const FLOAT: u32 = 5126;
const UNSIGNED_BYTE: u32 = 5121;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

pub const WRAP_REPEAT: u64 = 10497;
pub const WRAP_CLAMP: u64 = 33071;
const FILTER_LINEAR: u64 = 9729;
const FILTER_LINEAR_MIPMAP_LINEAR: u64 = 9987;

/// A parsed binary glTF: its JSON document and its one binary buffer.
#[derive(Debug, Clone)]
pub struct Glb {
    pub json: Value,
    pub bin: Vec<u8>,
}

impl Glb {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let word = |at: usize| -> Result<u32, String> {
            bytes
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .ok_or_else(|| "glb: truncated file".to_string())
        };
        if word(0)? != GLB_MAGIC || word(4)? != 2 {
            return Err("glb: not a glTF 2.0 binary".into());
        }
        let total = (word(8)? as usize).min(bytes.len());
        let mut at = 12;
        let mut json_doc: Option<Value> = None;
        let mut bin: Option<Vec<u8>> = None;
        while at + 8 <= total {
            let len = word(at)? as usize;
            let kind = word(at + 4)?;
            let body = bytes
                .get(at + 8..at + 8 + len)
                .ok_or_else(|| "glb: chunk runs past the end of the file".to_string())?;
            match kind {
                CHUNK_JSON if json_doc.is_none() => {
                    json_doc = Some(
                        serde_json::from_slice(body)
                            .map_err(|e| format!("glb: bad JSON chunk: {e}"))?,
                    );
                }
                CHUNK_BIN if bin.is_none() => bin = Some(body.to_vec()),
                _ => {
                    return Err(format!(
                        "glb: unexpected chunk 0x{kind:08x}; core's layout may have changed"
                    ))
                }
            }
            at += 8 + len;
        }
        let json_doc = json_doc.ok_or_else(|| "glb: no JSON chunk".to_string())?;
        let buffers = json_doc["buffers"].as_array().map_or(0, Vec::len);
        if buffers > 1 || json_doc["buffers"][0].get("uri").is_some() {
            return Err("glb: expected one embedded buffer; core's layout may have changed".into());
        }
        Ok(Self {
            json: json_doc,
            bin: bin.unwrap_or_default(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut doc = self.json.clone();
        let mut bin = self.bin.clone();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        doc["buffers"] = json!([{ "byteLength": bin.len() }]);
        let mut js = doc.to_string().into_bytes();
        while js.len() % 4 != 0 {
            js.push(b' ');
        }
        let total = 12 + 8 + js.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total);
        for w in [GLB_MAGIC, 2, total as u32, js.len() as u32, CHUNK_JSON] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&js);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    /// Names of every glTF material, in document order (duplicates kept).
    pub fn material_names(&self) -> Vec<String> {
        list(&self.json, "materials")
            .iter()
            .map(|m| m["name"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// The raw bytes of a buffer view.
    pub fn view_bytes(&self, view: usize) -> Result<&[u8], String> {
        let bv = &self.json["bufferViews"][view];
        let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = bv["byteLength"]
            .as_u64()
            .ok_or_else(|| format!("glb: bufferView {view} has no byteLength"))?
            as usize;
        self.bin
            .get(off..off + len)
            .ok_or_else(|| format!("glb: bufferView {view} runs past the buffer"))
    }

    /// Read a float accessor as `count` rows of `width` floats.
    pub fn read_floats(&self, acc: usize, width: usize) -> Result<Vec<f32>, String> {
        let (data, count, stride) = self.accessor_bytes(acc, FLOAT, width * 4)?;
        let mut out = Vec::with_capacity(count * width);
        for i in 0..count {
            for k in 0..width {
                let at = i * stride + k * 4;
                let b = data
                    .get(at..at + 4)
                    .ok_or_else(|| format!("glb: accessor {acc} runs past its view"))?;
                out.push(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            }
        }
        Ok(out)
    }

    /// Read an index accessor of any unsigned integer type.
    pub fn read_indices(&self, acc: usize) -> Result<Vec<u32>, String> {
        let ctype = self.json["accessors"][acc]["componentType"]
            .as_u64()
            .unwrap_or(0) as u32;
        let size = match ctype {
            UNSIGNED_BYTE => 1,
            UNSIGNED_SHORT => 2,
            UNSIGNED_INT => 4,
            other => {
                return Err(format!(
                    "glb: index accessor {acc} has component type {other}"
                ))
            }
        };
        let (data, count, stride) = self.accessor_bytes(acc, ctype, size)?;
        (0..count)
            .map(|i| {
                let at = i * stride;
                let b = data
                    .get(at..at + size)
                    .ok_or_else(|| format!("glb: accessor {acc} runs past its view"))?;
                Ok(match size {
                    1 => u32::from(b[0]),
                    2 => u32::from(u16::from_le_bytes([b[0], b[1]])),
                    _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                })
            })
            .collect()
    }

    fn accessor_bytes(
        &self,
        acc: usize,
        ctype: u32,
        elem: usize,
    ) -> Result<(&[u8], usize, usize), String> {
        let a = &self.json["accessors"][acc];
        if a["componentType"].as_u64() != Some(u64::from(ctype)) {
            return Err(format!(
                "glb: accessor {acc} has an unexpected component type"
            ));
        }
        let view = a["bufferView"]
            .as_u64()
            .ok_or_else(|| format!("glb: accessor {acc} has no bufferView"))?
            as usize;
        let count = a["count"].as_u64().unwrap_or(0) as usize;
        let off = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = self.json["bufferViews"][view]["byteStride"]
            .as_u64()
            .map_or(elem, |s| s as usize);
        let data = self.view_bytes(view)?;
        Ok((data.get(off..).unwrap_or(&[]), count, stride))
    }

    fn push_view(&mut self, data: &[u8], target: Option<u32>) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let mut bv = json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": data.len() });
        if let Some(t) = target {
            bv["target"] = json!(t);
        }
        self.bin.extend_from_slice(data);
        push(&mut self.json, "bufferViews", bv)
    }

    fn push_f32_accessor(&mut self, rows: &[f32], width: usize, ty: &str, bounds: bool) -> usize {
        let bytes: Vec<u8> = rows.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.push_view(&bytes, Some(ARRAY_BUFFER));
        let mut acc = json!({ "bufferView": view, "componentType": FLOAT, "count": rows.len() / width, "type": ty });
        if bounds {
            let mut lo = vec![f32::INFINITY; width];
            let mut hi = vec![f32::NEG_INFINITY; width];
            for row in rows.chunks(width) {
                for k in 0..width {
                    lo[k] = lo[k].min(row[k]);
                    hi[k] = hi[k].max(row[k]);
                }
            }
            acc["min"] = json!(lo);
            acc["max"] = json!(hi);
        }
        push(&mut self.json, "accessors", acc)
    }
}

/// The array at `key`, or an empty slice.
pub fn list<'a>(doc: &'a Value, key: &str) -> &'a [Value] {
    doc[key].as_array().map_or(&[], Vec::as_slice)
}

/// Append to the array at `key` (creating it) and return the new index.
fn push(doc: &mut Value, key: &str, item: Value) -> usize {
    if !doc[key].is_array() {
        doc[key] = json!([]);
    }
    let arr = doc[key].as_array_mut().expect("just made an array");
    arr.push(item);
    arr.len() - 1
}

/// Add the texture set to a core export. `meters_per_unit` converts decal geometry to the
/// export frame (metres, Y-up), as core converts `POSITION`. Returns one line per decal.
pub fn apply(
    glb: &mut Glb,
    set: &TextureSet,
    images: &ImageStore,
    meters_per_unit: f64,
) -> Result<Vec<String>, String> {
    check_material_keys(glb, set)?;
    let mut tex = TextureTable::default();
    let mut report = Vec::new();
    let mats_len = list(&glb.json, "materials").len();
    let mut normal_mapped = vec![false; mats_len];
    for (mi, mapped) in normal_mapped.iter_mut().enumerate() {
        let name = glb.json["materials"][mi]["name"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let Some(rule) = set.materials.get(&name) else {
            continue;
        };
        for (slot, path) in rule.maps() {
            let Some(path) = path else { continue };
            let t = tex.texture(glb, images, path, WRAP_REPEAT)?;
            let m = &mut glb.json["materials"][mi];
            match slot {
                MapSlot::Base => {
                    m["pbrMetallicRoughness"]["baseColorTexture"] = json!({ "index": t })
                }
                MapSlot::Orm => {
                    // One picture, glTF's channel layout: R occlusion, G roughness, B metallic.
                    m["pbrMetallicRoughness"]["metallicRoughnessTexture"] = json!({ "index": t });
                    m["occlusionTexture"] = json!({ "index": t });
                }
                MapSlot::Normal => {
                    m["normalTexture"] = json!({ "index": t });
                    *mapped = true;
                }
                MapSlot::Emissive => {
                    m["emissiveTexture"] = json!({ "index": t });
                    // glTF multiplies the map by the factor, which core leaves out when unset.
                    if m.get("emissiveFactor").is_none() {
                        m["emissiveFactor"] = json!([1.0, 1.0, 1.0]);
                    }
                }
            }
        }
        let m = &mut glb.json["materials"][mi];
        if let Some(c) = rule.mask_cutoff {
            m["alphaMode"] = json!("MASK");
            m["alphaCutoff"] = json!(c);
        }
    }
    add_tangents(glb, &normal_mapped)?;
    for d in &set.decals {
        add_decal(glb, &mut tex, images, d, meters_per_unit)?;
        report.push(format!(
            "decal_{}: {} {}x{} at ({}, {}, {})",
            d.name,
            d.image.display(),
            d.size[0],
            d.size[1],
            d.at[0],
            d.at[1],
            d.at[2]
        ));
    }
    Ok(report)
}

/// Every key must name an exported material (INV-7).
fn check_material_keys(glb: &Glb, set: &TextureSet) -> Result<(), String> {
    let mut names = glb.material_names();
    names.sort();
    names.dedup();
    for key in set.materials.keys() {
        if !names.contains(key) {
            let have = if names.is_empty() {
                "none (give the faces a mat(\"name\") first)".to_string()
            } else {
                names.join(", ")
            };
            return Err(format!(
                "texture set names material '{key}', which the exported model does not have; its materials are: {have}"
            ));
        }
    }
    Ok(())
}

/// Images, samplers and textures, each added once and in first-use order (INV-9).
#[derive(Default)]
struct TextureTable {
    image_slot: BTreeMap<usize, usize>,
    sampler_slot: BTreeMap<u64, usize>,
    texture_slot: BTreeMap<(usize, usize), usize>,
}

impl TextureTable {
    fn texture(
        &mut self,
        glb: &mut Glb,
        images: &ImageStore,
        path: &std::path::Path,
        wrap: u64,
    ) -> Result<usize, String> {
        let idx = images
            .index_of(path)
            .ok_or_else(|| format!("image '{}' was not loaded", path.display()))?;
        let image = match self.image_slot.get(&idx) {
            Some(&i) => i,
            None => {
                let img = &images.images[idx];
                let view = glb.push_view(&img.bytes, None);
                let i = push(
                    &mut glb.json,
                    "images",
                    json!({ "bufferView": view, "mimeType": img.mime.as_str() }),
                );
                self.image_slot.insert(idx, i);
                i
            }
        };
        let sampler = *self.sampler_slot.entry(wrap).or_insert_with(|| {
            push(
                &mut glb.json,
                "samplers",
                json!({ "magFilter": FILTER_LINEAR, "minFilter": FILTER_LINEAR_MIPMAP_LINEAR, "wrapS": wrap, "wrapT": wrap }),
            )
        });
        Ok(*self
            .texture_slot
            .entry((image, sampler))
            .or_insert_with(|| {
                push(
                    &mut glb.json,
                    "textures",
                    json!({ "source": image, "sampler": sampler }),
                )
            }))
    }
}

/// Add a `TANGENT` accessor to every primitive whose material has a normal map (INV-10).
fn add_tangents(glb: &mut Glb, normal_mapped: &[bool]) -> Result<(), String> {
    let meshes = list(&glb.json, "meshes").len();
    for mi in 0..meshes {
        let prims = list(&glb.json["meshes"][mi], "primitives").len();
        for pi in 0..prims {
            let prim = glb.json["meshes"][mi]["primitives"][pi].clone();
            let Some(mat) = prim["material"].as_u64() else {
                continue;
            };
            if !normal_mapped.get(mat as usize).copied().unwrap_or(false) {
                continue;
            }
            let attr = |k: &str| prim["attributes"][k].as_u64().map(|v| v as usize);
            let (Some(pos), Some(nrm), Some(uv), Some(ind)) = (
                attr("POSITION"),
                attr("NORMAL"),
                attr("TEXCOORD_0"),
                prim["indices"].as_u64(),
            ) else {
                return Err(format!("glb: mesh {mi} has a normal map but lacks POSITION, NORMAL, TEXCOORD_0 or indices"));
            };
            let tangents = compute_tangents(
                &glb.read_floats(pos, 3)?,
                &glb.read_floats(nrm, 3)?,
                &glb.read_floats(uv, 2)?,
                &glb.read_indices(ind as usize)?,
            );
            let acc = glb.push_f32_accessor(&tangents, 4, "VEC4", false);
            glb.json["meshes"][mi]["primitives"][pi]["attributes"]["TANGENT"] = json!(acc);
        }
    }
    Ok(())
}

/// Per-vertex tangents: triangle tangents summed onto shared vertices, then Gram-Schmidt
/// orthogonalised against the normal. w = ±1 gives the bitangent's handedness.
pub fn compute_tangents(pos: &[f32], nrm: &[f32], uv: &[f32], indices: &[u32]) -> Vec<f32> {
    let n_verts = pos.len() / 3;
    let p = |i: usize| {
        [
            f64::from(pos[3 * i]),
            f64::from(pos[3 * i + 1]),
            f64::from(pos[3 * i + 2]),
        ]
    };
    let t = |i: usize| [f64::from(uv[2 * i]), f64::from(uv[2 * i + 1])];
    let mut tan = vec![[0.0f64; 3]; n_verts];
    let mut bit = vec![[0.0f64; 3]; n_verts];
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if a.max(b).max(c) >= n_verts {
            continue;
        }
        let e1 = sub(p(b), p(a));
        let e2 = sub(p(c), p(a));
        let (du1, dv1) = (t(b)[0] - t(a)[0], t(b)[1] - t(a)[1]);
        let (du2, dv2) = (t(c)[0] - t(a)[0], t(c)[1] - t(a)[1]);
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() < 1e-20 {
            continue;
        }
        let r = 1.0 / det;
        let s = scale(sub(scale(e1, dv2), scale(e2, dv1)), r);
        let bt = scale(sub(scale(e2, du1), scale(e1, du2)), r);
        for v in [a, b, c] {
            tan[v] = add(tan[v], s);
            bit[v] = add(bit[v], bt);
        }
    }
    let mut out = Vec::with_capacity(n_verts * 4);
    for v in 0..n_verts {
        let n = normalize([
            f64::from(nrm[3 * v]),
            f64::from(nrm[3 * v + 1]),
            f64::from(nrm[3 * v + 2]),
        ])
        .unwrap_or([0.0, 0.0, 1.0]);
        let ortho = sub(tan[v], scale(n, dot(n, tan[v])));
        let t = normalize(ortho).unwrap_or_else(|| any_perpendicular(n));
        // `bit` is dP/dv, and glTF's v runs down the picture while a normal map's green
        // channel points up it, so glTF's bitangent cross(N, T) * w must oppose `bit`.
        let w = if dot(cross(n, t), bit[v]) > 0.0 {
            -1.0
        } else {
            1.0
        };
        out.extend_from_slice(&[t[0] as f32, t[1] as f32, t[2] as f32, w]);
    }
    out
}

fn any_perpendicular(n: [f64; 3]) -> [f64; 3] {
    let helper = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let t = sub(helper, scale(n, dot(n, helper)));
    normalize(t).unwrap_or([1.0, 0.0, 0.0])
}

/// A single-sided, alpha-masked rectangle with its own node, mesh and material.
fn add_decal(
    glb: &mut Glb,
    tex: &mut TextureTable,
    images: &ImageStore,
    d: &Decal,
    k: f64,
) -> Result<(), String> {
    let n = normalize(d.normal)
        .ok_or_else(|| format!("decal '{}': normal must not be zero", d.name))?;
    // `TextureSet` already refuses an `up` parallel to `normal`; this only guards the maths.
    let up = normalize(sub(d.up, scale(n, dot(n, d.up))))
        .ok_or_else(|| format!("decal '{}': up must not be parallel to normal", d.name))?;
    let right = cross(up, n);
    let lift = d.lift.unwrap_or(0.0002 / k);
    let c = add(d.at, scale(n, lift));
    let (hw, hh) = (d.size[0] / 2.0, d.size[1] / 2.0);
    let corner = |sx: f64, sy: f64| add(add(c, scale(right, sx * hw)), scale(up, sy * hh));
    // Bottom-left, bottom-right, top-right, top-left; counter-clockwise seen from the front.
    let model = [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ];
    let to_export =
        |v: [f64; 3], s: f64| [(v[0] * s) as f32, (v[2] * s) as f32, (-v[1] * s) as f32];
    let positions: Vec<f32> = model.iter().flat_map(|&v| to_export(v, k)).collect();
    let normals: Vec<f32> = (0..4).flat_map(|_| to_export(n, 1.0)).collect();
    // glTF puts v = 0 at the top of the picture.
    let uvs = [0.0f32, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let indices: Vec<u8> = [0u16, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();

    let texture = tex.texture(glb, images, &d.image, WRAP_CLAMP)?;
    let pos = glb.push_f32_accessor(&positions, 3, "VEC3", true);
    let nrm = glb.push_f32_accessor(&normals, 3, "VEC3", false);
    let uv = glb.push_f32_accessor(&uvs, 2, "VEC2", false);
    let iview = glb.push_view(&indices, Some(ELEMENT_ARRAY_BUFFER));
    let ind = push(
        &mut glb.json,
        "accessors",
        json!({ "bufferView": iview, "componentType": UNSIGNED_SHORT, "count": 6, "type": "SCALAR" }),
    );
    let name = format!("decal_{}", d.name);
    let mat = push(
        &mut glb.json,
        "materials",
        json!({
            "name": name,
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "baseColorTexture": { "index": texture },
                "metallicFactor": 0.0,
                "roughnessFactor": 0.9
            },
            "alphaMode": "MASK",
            "alphaCutoff": d.cutoff
        }),
    );
    let mesh = push(
        &mut glb.json,
        "meshes",
        json!({ "name": name, "primitives": [{
            "attributes": { "POSITION": pos, "NORMAL": nrm, "TEXCOORD_0": uv },
            "indices": ind, "material": mat, "mode": 4
        }]}),
    );
    let node = push(
        &mut glb.json,
        "nodes",
        json!({ "name": name, "mesh": mesh }),
    );
    let scene = glb.json["scene"].as_u64().unwrap_or(0) as usize;
    let roots = &mut glb.json["scenes"][scene]["nodes"];
    match roots.as_array_mut() {
        Some(list) => list.push(json!(node)),
        None => return Err("glb: the default scene has no node list".into()),
    }
    Ok(())
}

pub(crate) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = dot(a, a).sqrt();
    (len > 1e-12).then(|| scale(a, 1.0 / len))
}
