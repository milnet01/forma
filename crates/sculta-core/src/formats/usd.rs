//! Pure-Rust OpenUSD ASCII (`.usda`) and Apple USDZ (`.usdz`) importer & exporter.

use super::{
    check_face_corners, UsedNames, ensure_outward_winding_if_closed, exact_position_key, fmt_coord,
    mat4_apply, mat4_det3,
    mat4_from_axis_angle, mat4_identity, mat4_mul, push_unique_name, representative_color,
    unit_from_meters, MAX_IMPORT_BYTES, MAX_IMPORT_FACES, MAX_IMPORT_VERTS,
};
use crate::codecs::{read_zip_entries, write_zip_aligned_stored};
use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use crate::units::Unit;
use smallvec::SmallVec;
use std::collections::HashMap;
use std::fmt::Write;

fn usd_ident(raw: &str, used: &mut UsedNames) -> String {
    let mut out = String::with_capacity(raw.len().max(4));
    for (i, ch) in raw.chars().enumerate() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if i == 0 && ch.is_ascii_digit() {
                out.push('_');
            }
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("Mesh");
    }
    push_unique_name(&out, used)
}

/// Export a multi-part scene to OpenUSD ASCII (`.usda`) bytes.
///
/// `yup`: when `true`, converts Z-up vertices to Y-up `(x, z, -y)` and declares `upAxis = "Y"`.
pub fn write_scene_usda_bytes_with_unit(
    parts: &[(&str, &PolyMesh)],
    unit: Unit,
    yup: bool,
) -> Result<Vec<u8>, String> {
    let non_empty: Vec<(&str, &PolyMesh)> = parts
        .iter()
        .copied()
        .filter(|(_, m)| !m.verts.is_empty() && !m.faces.is_empty())
        .collect();
    if non_empty.is_empty() {
        return Err("cannot export empty scene to USDA".into());
    }

    let up_axis = if yup { "Y" } else { "Z" };
    let mpu = unit.meters_per_unit();
    let mut out = String::with_capacity(2048);
    let _ = writeln!(out, "#usda 1.0");
    let _ = writeln!(out, "(");
    let _ = writeln!(out, "    defaultPrim = \"ScultaScene\"");
    let _ = writeln!(
        out,
        "    doc = \"Exported by sculta-core {}\"",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "    metersPerUnit = {mpu}");
    let _ = writeln!(out, "    upAxis = \"{up_axis}\"");
    let _ = writeln!(out, ")");
    let _ = writeln!(out);
    let _ = writeln!(out, "def Xform \"ScultaScene\"");
    let _ = writeln!(out, "{{");

    // Emit UsdPreviewSurface materials scope.
    let mut used_names = UsedNames::new();
    let mut part_idents = Vec::with_capacity(non_empty.len());
    for &(name, _) in &non_empty {
        part_idents.push(usd_ident(name, &mut used_names));
    }

    let _ = writeln!(out, "    def Scope \"Materials\"");
    let _ = writeln!(out, "    {{");
    for (idx, &(_, mesh)) in non_empty.iter().enumerate() {
        let mat = mesh.materials.first().cloned().unwrap_or_else(|| {
            let col = representative_color(mesh);
            Material {
                color: col,
                ..Default::default()
            }
        });
        let r = crate::export::srgb_to_linear(mat.color[0]);
        let g = crate::export::srgb_to_linear(mat.color[1]);
        let b = crate::export::srgb_to_linear(mat.color[2]);
        let a = mat.color[3].clamp(0.0, 1.0);
        let er = crate::export::srgb_to_linear(mat.emissive[0]);
        let eg = crate::export::srgb_to_linear(mat.emissive[1]);
        let eb = crate::export::srgb_to_linear(mat.emissive[2]);
        let mat_name = format!("Mat_{idx}");
        let _ = writeln!(out, "        def Material \"{mat_name}\"");
        let _ = writeln!(out, "        {{");
        let _ = writeln!(
            out,
            "            token outputs:surface.connect = </ScultaScene/Materials/{mat_name}/Shader.outputs:surface>"
        );
        let _ = writeln!(out, "            def Shader \"Shader\"");
        let _ = writeln!(out, "            {{");
        let _ = writeln!(
            out,
            "                uniform token info:id = \"UsdPreviewSurface\""
        );
        let _ = writeln!(
            out,
            "                color3f inputs:diffuseColor = ({r:.5}, {g:.5}, {b:.5})"
        );
        let _ = writeln!(
            out,
            "                color3f inputs:emissiveColor = ({er:.5}, {eg:.5}, {eb:.5})"
        );
        let _ = writeln!(
            out,
            "                float inputs:metallic = {:.5}",
            mat.metallic.clamp(0.0, 1.0)
        );
        let _ = writeln!(
            out,
            "                float inputs:roughness = {:.5}",
            mat.roughness.clamp(0.0, 1.0)
        );
        let _ = writeln!(out, "                float inputs:opacity = {a:.5}");
        let _ = writeln!(out, "                float inputs:ior = {:.5}", mat.ior);
        let _ = writeln!(out, "                token outputs:surface");
        let _ = writeln!(out, "            }}");
        let _ = writeln!(out, "        }}");
    }
    let _ = writeln!(out, "    }}");

    for (idx, (&(_, mesh), ident)) in non_empty.iter().zip(&part_idents).enumerate() {
        let col = representative_color(mesh);
        let _ = writeln!(out, "    def Mesh \"{ident}\" (");
        let _ = writeln!(out, "        prepend apiSchemas = [\"MaterialBindingAPI\"]");
        let _ = writeln!(out, "    )");
        let _ = writeln!(out, "    {{");
        let _ = writeln!(out, "        uniform token subdivisionScheme = \"none\"");
        let _ = writeln!(
            out,
            "        rel material:binding = </ScultaScene/Materials/Mat_{idx}>"
        );
        let _ = writeln!(
            out,
            "        color3f[] primvars:displayColor = [({:.5}, {:.5}, {:.5})]",
            crate::export::srgb_to_linear(col[0]),
            crate::export::srgb_to_linear(col[1]),
            crate::export::srgb_to_linear(col[2])
        );

        let _ = write!(out, "        int[] faceVertexCounts = [");
        for (fi, f) in mesh.faces.iter().enumerate() {
            if fi > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{}", f.verts.len());
        }
        let _ = writeln!(out, "]");

        let _ = write!(out, "        int[] faceVertexIndices = [");
        let mut first = true;
        for f in &mesh.faces {
            for &vi in &f.verts {
                if !first {
                    out.push_str(", ");
                }
                first = false;
                let _ = write!(out, "{vi}");
            }
        }
        let _ = writeln!(out, "]");

        let _ = write!(out, "        point3f[] points = [");
        for (vi, v) in mesh.verts.iter().enumerate() {
            if vi > 0 {
                out.push_str(", ");
            }
            let p = if yup { Vec3::new(v.x, v.z, -v.y) } else { *v };
            let _ = write!(
                out,
                "({}, {}, {})",
                fmt_coord(p.x),
                fmt_coord(p.y),
                fmt_coord(p.z)
            );
        }
        let _ = writeln!(out, "]");
        let _ = writeln!(out, "    }}");
    }

    let _ = writeln!(out, "}}");
    Ok(out.into_bytes())
}

/// Export a single `PolyMesh` to OpenUSD ASCII (`.usda`) bytes.
pub fn write_usda_bytes_with_unit(
    mesh: &PolyMesh,
    unit: Unit,
    yup: bool,
) -> Result<Vec<u8>, String> {
    write_scene_usda_bytes_with_unit(&[("mesh", mesh)], unit, yup)
}

/// Export a multi-part scene to an uncompressed 64-byte-aligned Apple `.usdz` archive.
pub fn write_scene_usdz_bytes_with_unit(
    parts: &[(&str, &PolyMesh)],
    unit: Unit,
    yup: bool,
) -> Result<Vec<u8>, String> {
    let usda = write_scene_usda_bytes_with_unit(parts, unit, yup)?;
    Ok(write_zip_aligned_stored(&[("scene.usda", &usda)], 64))
}

/// Export a single `PolyMesh` to an uncompressed 64-byte-aligned Apple `.usdz` archive.
pub fn write_usdz_bytes_with_unit(
    mesh: &PolyMesh,
    unit: Unit,
    yup: bool,
) -> Result<Vec<u8>, String> {
    write_scene_usdz_bytes_with_unit(&[("mesh", mesh)], unit, yup)
}

// ---------------------------------------------------------------------------
// OpenUSD ASCII (.usda) & USDZ (.usdz) importer
// ---------------------------------------------------------------------------

fn strip_usda_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut in_str = false;
    let mut escaped = false;
    let mut in_comment = false;
    for ch in src.chars() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
                out.push('\n');
            }
            continue;
        }
        if in_str {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch == '"' {
            in_str = true;
            out.push(ch);
        } else if ch == '#' {
            in_comment = true;
        } else {
            out.push(ch);
        }
    }
    out
}

fn find_matching_delim(s: &str, open_idx: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut i = open_idx;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .filter(|tok| !tok.is_empty())
        .filter_map(|tok| tok.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect()
}

fn extract_bracket_attr<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    // Match `key = [...]` avoiding nested prim blocks by searching direct lines/segments.
    let mut search_from = 0usize;
    while let Some(rel) = body[search_from..].find(key) {
        let pos = search_from + rel;
        let before_ok = pos == 0
            || body.as_bytes()[pos - 1].is_ascii_whitespace()
            || matches!(body.as_bytes()[pos - 1], b':' | b';');
        let after = pos + key.len();
        if before_ok {
            let rest = &body[after..];
            let trimmed = rest.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let after_eq_trim = after_eq.trim_start();
                if after_eq_trim.starts_with('[') {
                    let lb = body.len() - after_eq_trim.len();
                    return find_matching_delim(body, lb, b'[', b']').map(|rb| &body[lb + 1..rb]);
                }
            }
        }
        search_from = after;
    }
    None
}

fn extract_paren_attr<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(rel) = body[search_from..].find(key) {
        let pos = search_from + rel;
        let before_ok = pos == 0
            || body.as_bytes()[pos - 1].is_ascii_whitespace()
            || matches!(body.as_bytes()[pos - 1], b':' | b';');
        let after = pos + key.len();
        if before_ok {
            let rest = body[after..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let val = after_eq.trim_start();
                if val.starts_with('(') {
                    let lp = body.len() - val.len();
                    return find_matching_delim(body, lp, b'(', b')').map(|rp| &body[lp + 1..rp]);
                }
            }
        }
        search_from = after;
    }
    None
}

fn extract_scalar_attr(body: &str, key: &str) -> Option<f64> {
    let mut search_from = 0usize;
    while let Some(rel) = body[search_from..].find(key) {
        let pos = search_from + rel;
        let before_ok = pos == 0
            || body.as_bytes()[pos - 1].is_ascii_whitespace()
            || matches!(body.as_bytes()[pos - 1], b':' | b';');
        let after = pos + key.len();
        if before_ok {
            let rest = body[after..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let val_tok = after_eq
                    .trim_start()
                    .split(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | ',' | ')'))
                    .next()
                    .unwrap_or("");
                if let Ok(v) = val_tok.parse::<f64>() {
                    if v.is_finite() {
                        return Some(v);
                    }
                }
            }
        }
        search_from = after;
    }
    None
}

/// The matrix of one transform; `None` when the file gives it no value, which leaves it out.
fn eval_usd_xform_op(own_body: &str, op: &str) -> Result<Option<[[f64; 4]; 4]>, String> {
    let kind = op.strip_prefix("xformOp:").and_then(|k| k.split(':').next()).unwrap_or("");
    let nums = || extract_paren_attr(own_body, op).map(parse_numbers).unwrap_or_default();
    let turn = |axis: char, deg: f64| {
        let axis = match axis {
            'X' => Vec3::X,
            'Y' => Vec3::Y,
            _ => Vec3::Z,
        };
        mat4_from_axis_angle(axis, deg.to_radians())
    };
    Ok(match kind {
        "transform" => {
            let n = nums();
            (n.len() == 16).then(|| {
                let mut m = [[0.0f64; 4]; 4];
                for r in 0..4 {
                    for c in 0..4 {
                        m[c][r] = n[r * 4 + c];
                    }
                }
                m
            })
        }
        "translate" => nums().first_chunk::<3>().map(|t| {
            let mut m = mat4_identity();
            (0..3).for_each(|k| m[k][3] = t[k]);
            m
        }),
        "scale" => nums().first_chunk::<3>().map(|s| {
            let mut m = mat4_identity();
            (0..3).for_each(|k| m[k][k] = s[k]);
            m
        }),
        "rotateX" | "rotateY" | "rotateZ" => {
            extract_scalar_attr(own_body, op).map(|deg| turn(kind.chars().last().unwrap_or('Z'), deg))
        }
        // The angles are always given as x, y, z; the name says which turn comes first.
        "rotateXYZ" | "rotateXZY" | "rotateYXZ" | "rotateYZX" | "rotateZXY" | "rotateZYX" => {
            nums().first_chunk::<3>().map(|deg| {
                kind["rotate".len()..].chars().fold(mat4_identity(), |m, axis| {
                    let k = usize::from(axis != 'X') + usize::from(axis == 'Z');
                    mat4_mul(turn(axis, deg[k]), m)
                })
            })
        }
        // A quaternion, its real part first.
        "orient" => nums().first_chunk::<4>().map(|&[w, x, y, z]| {
            let v = Vec3::new(x, y, z);
            mat4_from_axis_angle(v, 2.0 * v.len().atan2(w))
        }),
        _ => return Err(format!("USDA transform '{op}' is not supported")),
    })
}

/// The inverse of a transform whose last row is 0 0 0 1; `None` when it flattens space.
fn invert_affine(m: &[[f64; 4]; 4]) -> Option<[[f64; 4]; 4]> {
    let det = mat4_det3(m);
    if !(det.is_finite() && det != 0.0) {
        return None;
    }
    let mut out = mat4_identity();
    for (r, row) in out.iter_mut().enumerate().take(3) {
        for (c, cell) in row.iter_mut().enumerate().take(3) {
            let (a, b) = ((c + 1) % 3, (c + 2) % 3);
            let (p, q) = ((r + 1) % 3, (r + 2) % 3);
            *cell = (m[a][p] * m[b][q] - m[a][q] * m[b][p]) / det;
        }
    }
    let moved = mat4_apply(&out, Vec3::new(m[0][3], m[1][3], m[2][3]));
    (out[0][3], out[1][3], out[2][3]) = (-moved.x, -moved.y, -moved.z);
    Some(out)
}

/// The most transforms on one prim. Each is looked up in the prim's text.
const MAX_USD_XFORM_OPS: usize = 64;

/// Where a prim stands in the scene, given where its parent does.
fn prim_world_xform(own_body: &str, parent: [[f64; 4]; 4]) -> Result<[[f64; 4]; 4], String> {
    let mut m = parent;
    if let Some(order_str) = extract_bracket_attr(own_body, "xformOpOrder") {
        // Every second piece between quotes is a name.
        for (n, op) in order_str.split('"').skip(1).step_by(2).map(str::trim).enumerate() {
            if n >= MAX_USD_XFORM_OPS {
                return Err(format!("USDA prim has more than {MAX_USD_XFORM_OPS} transforms"));
            }
            if op == "!resetXformStack!" {
                m = mat4_identity();
                continue;
            }
            let (inverse, op) = op.strip_prefix("!invert!").map_or((false, op), |op| (true, op));
            if let Some(op_mat) = eval_usd_xform_op(own_body, op)? {
                let op_mat = if inverse {
                    invert_affine(&op_mat).ok_or_else(|| format!("USDA transform '{op}' has no inverse"))?
                } else {
                    op_mat
                };
                m = mat4_mul(m, op_mat);
            }
        }
        return Ok(m);
    }

    if let Some(mat) = eval_usd_xform_op(own_body, "xformOp:transform")? {
        return Ok(mat4_mul(m, mat));
    }
    for op in [
        "xformOp:translate",
        "xformOp:rotateXYZ",
        "xformOp:rotateZ",
        "xformOp:rotateY",
        "xformOp:rotateX",
        "xformOp:scale",
    ] {
        if let Some(op_mat) = eval_usd_xform_op(own_body, op)? {
            m = mat4_mul(m, op_mat);
        }
    }
    Ok(m)
}

/// The longest prim path kept, so that a long name with many children stays cheap.
const MAX_USD_PATH: usize = 512;

/// The path of a child prim; `None` when it, or that of its parent, is too long.
fn child_path(parent: Option<&str>, name: &str) -> Option<String> {
    parent.filter(|p| p.len() + name.len() < MAX_USD_PATH).map(|p| format!("{p}/{name}"))
}

/// The path of the material that a prim binds.
fn bound_material(own_body: &str) -> Option<String> {
    own_body.match_indices("material:binding").find_map(|(at, key)| {
        let path = own_body[at + key.len()..].trim_start().strip_prefix('=')?.trim_start().strip_prefix('<')?;
        let len = path.bytes().take(MAX_USD_PATH + 1).position(|b| b == b'>')?;
        Some(path[..len].to_string())
    })
}

/// What a `UsdPreviewSurface` shader sets. The colour is apart, as a texture may stand in for it.
struct UsdMaterial {
    material: Material,
    has_color: bool,
}

fn read_usd_material(name: &str, body: &str) -> Result<Option<UsdMaterial>, String> {
    let (_, shaders) = split_own_and_children(body)?;
    for (kind, _, shader) in shaders {
        if kind != "Shader" || !shader.contains("\"UsdPreviewSurface\"") {
            continue;
        }
        let color = |key: &str| {
            let nums = parse_numbers(extract_paren_attr(shader, key)?);
            nums.first_chunk::<3>().map(|c| c.map(|v| v.max(0.0) as f32))
        };
        let number = |key: &str, default: f64| extract_scalar_attr(shader, key).unwrap_or(default) as f32;
        let mut material = Material {
            name: name.to_string(),
            metallic: number("inputs:metallic", 0.0).clamp(0.0, 1.0),
            roughness: number("inputs:roughness", 0.5).clamp(0.0, 1.0),
            ior: number("inputs:ior", 1.5).clamp(1.0, 3.0),
            ..Default::default()
        };
        let diffuse = color("inputs:diffuseColor");
        if let Some([r, g, b]) = diffuse {
            material.color = crate::export::linear_rgba_to_srgb([r, g, b, 1.0]);
        }
        material.color[3] = number("inputs:opacity", 1.0).clamp(0.0, 1.0);
        if let Some(glow) = color("inputs:emissiveColor") {
            let strength = glow.iter().copied().fold(1.0, f32::max);
            let [r, g, b, _] =
                crate::export::linear_rgba_to_srgb([glow[0] / strength, glow[1] / strength, glow[2] / strength, 1.0]);
            material.emissive = [r, g, b];
            material.emissive_strength = strength;
        }
        return Ok(Some(UsdMaterial { material, has_color: diffuse.is_some() }));
    }
    Ok(None)
}

/// Brackets left unclosed in one block; finding that out costs a scan to the end each time.
const MAX_USD_UNCLOSED: usize = 64;

/// A child prim: its kind, its name and what its braces hold.
type UsdPrim<'a> = (&'a str, &'a str, &'a str);

/// A block's own text, and its child prims.
type UsdBlock<'a> = (String, Vec<UsdPrim<'a>>);

/// The kind and name of the prim whose `def` or `over` starts `s`, and where its name ends.
fn prim_header(s: &str) -> Option<(&str, &str, usize)> {
    let after_kw = s[s.find(' ')?..].trim_start();
    let kind_len = after_kw.find(|c: char| !(c.is_alphanumeric() || c == '_'))?;
    let (kind, rest) = after_kw.split_at(kind_len);
    let name = rest.trim_start().strip_prefix('"')?;
    let len = name.find('"')?;
    Some((kind, &name[..len], s.len() - name.len() + len + 1))
}

fn split_own_and_children(body: &str) -> Result<UsdBlock<'_>, String> {
    let mut own_text = String::new();
    let mut children: Vec<UsdPrim> = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0usize;
    let mut unclosed = 0usize;
    let mut no_end = || {
        unclosed += 1;
        if unclosed > MAX_USD_UNCLOSED {
            return Err(format!("USDA has more than {MAX_USD_UNCLOSED} unclosed brackets"));
        }
        Ok(())
    };
    let skip_space = |at: usize| at + (body.len() - at - body[at..].trim_start().len());

    while i < bytes.len() {
        let is_kw = (body[i..].starts_with("def ") || body[i..].starts_with("over "))
            && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b';');
        if let Some((kind, name, end)) = is_kw.then(|| prim_header(&body[i..])).flatten() {
            // The prim's metadata, in brackets, may hold braces of its own.
            let mut at = skip_space(i + end);
            let mut metadata_closed = true;
            if bytes.get(at) == Some(&b'(') {
                if let Some(close) = find_matching_delim(body, at, b'(', b')') {
                    at = skip_space(close + 1);
                } else {
                    metadata_closed = false;
                    no_end()?;
                }
            }
            if metadata_closed && bytes.get(at) == Some(&b'{') {
                if let Some(close) = find_matching_delim(body, at, b'{', b'}') {
                    children.push((kind, name, &body[at + 1..close]));
                    i = close + 1;
                    continue;
                }
                no_end()?;
            } else if metadata_closed {
                // No braces: not a prim. Read on after what was just searched.
                own_text.push_str(&body[i..at]);
                i = at;
                continue;
            }
        }
        let ch = body[i..].chars().next().unwrap_or(' ');
        own_text.push(ch);
        i += ch.len_utf8();
    }
    Ok((own_text, children))
}

struct UsdParseCtx {
    is_yup: bool,
    parts: Vec<(String, PolyMesh)>,
    used_names: UsedNames,
    total_faces: usize,
    materials: HashMap<String, UsdMaterial>,
    bindings: Vec<UsdBindings>,
}

/// The materials that one part uses, by path. They may stand later in the file than the part.
struct UsdBindings {
    whole: Option<String>,
    /// Faces of the part with a material of their own.
    subsets: Vec<(String, Vec<usize>)>,
}

/// Where a block stands: its place in the scene, its path, and the material it gives its prims.
struct UsdPlace {
    xf: [[f64; 4]; 4],
    /// `None` when it is too long to keep.
    path: Option<String>,
    material: Option<String>,
}

impl UsdPlace {
    fn child(&self, name: &str, own_body: &str) -> Result<Self, String> {
        Ok(Self {
            xf: prim_world_xform(own_body, self.xf)?,
            path: child_path(self.path.as_deref(), name),
            material: bound_material(own_body).or_else(|| self.material.clone()),
        })
    }
}

fn parse_usda_block(body: &str, place: &UsdPlace, depth: usize, ctx: &mut UsdParseCtx) -> Result<(), String> {
    let (_, children) = split_own_and_children(body)?;
    parse_usda_prims(children, place, depth, ctx)
}

fn parse_usda_prims(
    prims: Vec<UsdPrim>,
    parent: &UsdPlace,
    depth: usize,
    ctx: &mut UsdParseCtx,
) -> Result<(), String> {
    if depth > 64 {
        return Err("USDA prim hierarchy exceeds max nesting depth".into());
    }
    for (kind, name, child_body) in prims {
        if kind == "Material" {
            if let Some(material) = read_usd_material(name, child_body)? {
                if let Some(path) = child_path(parent.path.as_deref(), name) {
                    ctx.materials.insert(path, material);
                }
            }
            continue;
        }
        if kind == "Shader" {
            continue;
        }
        // Direct statements apart from child prims, so that attributes are not taken from a child.
        let (own_text, grandchildren) = split_own_and_children(child_body)?;
        let place = parent.child(name, &own_text)?;
        if kind == "Mesh" {
            let (mesh_own, child_xf) = (&own_text, place.xf);
            let pts_str = extract_bracket_attr(mesh_own, "points");
            let counts_str = extract_bracket_attr(mesh_own, "faceVertexCounts");
            let indices_str = extract_bracket_attr(mesh_own, "faceVertexIndices");
            if let (Some(ps), Some(cs), Some(is)) = (pts_str, counts_str, indices_str) {
                let pnums = parse_numbers(ps);
                let cnums = parse_numbers(cs);
                let inums = parse_numbers(is);
                if pnums.len() / 3 > MAX_IMPORT_VERTS {
                    return Err(format!(
                        "USDA exceeds max vertex budget ({MAX_IMPORT_VERTS})"
                    ));
                }
                let flip = mat4_det3(&child_xf) < 0.0;
                let mut raw_pts = Vec::with_capacity(pnums.len() / 3);
                for chunk in pnums.chunks_exact(3) {
                    let wp = mat4_apply(&child_xf, Vec3::new(chunk[0], chunk[1], chunk[2]));
                    let zp = if ctx.is_yup {
                        Vec3::new(wp.x, -wp.z, wp.y)
                    } else {
                        wp
                    };
                    raw_pts.push(zp);
                }

                let mut mesh = PolyMesh::new();
                if let Some(dcol) = extract_bracket_attr(mesh_own, "primvars:displayColor") {
                    let cvals = parse_numbers(dcol);
                    if cvals.len() >= 3 {
                        let alpha = extract_bracket_attr(mesh_own, "primvars:displayOpacity")
                            .and_then(|s| parse_numbers(s).first().copied())
                            .map(|v| (v as f32).clamp(0.0, 1.0))
                            .unwrap_or(1.0);
                        mesh.materials.push(Material {
                            name: if name.is_empty() {
                                "usd_mat".to_string()
                            } else {
                                name.to_string()
                            },
                            color: crate::export::linear_rgba_to_srgb([
                                cvals[0] as f32,
                                cvals[1] as f32,
                                cvals[2] as f32,
                                alpha,
                            ]),
                            ..Default::default()
                        });
                    }
                }
                let mut weld: HashMap<(u64, u64, u64), usize> = HashMap::new();
                let imported_tag = [crate::mesh::Tag::from("imported")];
                // Which face of the part each face of the file became.
                let mut face_at: Vec<Option<usize>> = Vec::with_capacity(cnums.len());
                let mut cursor = 0usize;
                for &cf in &cnums {
                    face_at.push(None);
                    if cf < 3.0 {
                        cursor = cursor.saturating_add(cf.max(0.0) as usize);
                        continue;
                    }
                    let cnt = cf as usize;
                    if cnt > inums.len().saturating_sub(cursor) {
                        return Err("USDA faceVertexIndices truncated".into());
                    }
                    check_face_corners(cnt, "USDA")?;
                    if ctx.total_faces >= MAX_IMPORT_FACES {
                        return Err(format!("USDA exceeds max face budget ({MAX_IMPORT_FACES})"));
                    }
                    let mut ring: SmallVec<[usize; 4]> = SmallVec::new();
                    for &idx_f in &inums[cursor..cursor + cnt] {
                        if idx_f < 0.0 {
                            return Err("USDA negative face vertex index".into());
                        }
                        let raw_vi = idx_f as usize;
                        let Some(&p) = raw_pts.get(raw_vi) else {
                            return Err("USDA face vertex index out of bounds".into());
                        };
                        let vi = *weld
                            .entry(exact_position_key(p))
                            .or_insert_with(|| mesh.add_vert(p));
                        if ring.last() != Some(&vi) {
                            ring.push(vi);
                        }
                    }
                    cursor += cnt;
                    if ring.len() >= 3 && ring.first() == ring.last() {
                        ring.pop();
                    }
                    if flip {
                        ring.reverse();
                    }
                    if ring.len() >= 3 {
                        let fi = mesh.add_face_with_tags(ring, 0, None, &imported_tag);
                        if let Some(made) = face_at.last_mut() {
                            *made = Some(fi);
                        }
                        ctx.total_faces += 1;
                    }
                }
                if !mesh.faces.is_empty() {
                    ensure_outward_winding_if_closed(&mut mesh);
                    let unique = push_unique_name(name, &mut ctx.used_names);
                    ctx.parts.push((unique, mesh));
                    let mut subsets = Vec::new();
                    for &(_, _, subset) in grandchildren.iter().filter(|(kind, _, _)| *kind == "GeomSubset") {
                        if let (Some(path), Some(indices)) = (bound_material(subset), extract_bracket_attr(subset, "indices")) {
                            let faces = parse_numbers(indices)
                                .into_iter()
                                .filter(|i| *i >= 0.0 && i.fract() == 0.0)
                                .filter_map(|i| face_at.get(i as usize).copied().flatten())
                                .collect();
                            subsets.push((path, faces));
                        }
                    }
                    ctx.bindings.push(UsdBindings { whole: place.material.clone(), subsets });
                }
            }
        }
        parse_usda_prims(grandchildren, &place, depth + 1, ctx)?;
    }
    Ok(())
}

/// Gives each part the materials it binds. One that the file lacks leaves the part as it is.
fn bind_usd_materials(ctx: &mut UsdParseCtx) {
    for ((_, mesh), bindings) in ctx.parts.iter_mut().zip(&ctx.bindings) {
        let shown = mesh.materials.first().map(|m| m.color);
        let find = |path: &String| {
            ctx.materials.get(path).map(|found| {
                let mut material = found.material.clone();
                if let (false, Some([r, g, b, _])) = (found.has_color, shown) {
                    material.color = [r, g, b, material.color[3]];
                }
                material
            })
        };
        if let Some(material) = bindings.whole.as_ref().and_then(find) {
            mesh.materials = vec![material];
        }
        let mut slots: HashMap<&String, u16> = HashMap::new();
        for (path, faces) in &bindings.subsets {
            let Some(material) = find(path) else { continue };
            if mesh.materials.is_empty() {
                mesh.materials.push(Material::default());
            }
            let Ok(next) = u16::try_from(mesh.materials.len()) else { break };
            let slot = *slots.entry(path).or_insert(next);
            if slot == next {
                mesh.materials.push(material);
            }
            faces.iter().for_each(|&fi| mesh.faces[fi].mat_id = slot);
        }
    }
}

/// Import an OpenUSD ASCII (`.usda`) file as `(declared_unit, is_yup, Vec<(part_name, PolyMesh)>)`.
///
/// Returned geometry is normalized to Sculta's Z-up convention in the file's declared unit.
pub fn read_usda_parts(bytes: &[u8]) -> Result<(Unit, bool, super::NamedParts), String> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!("USDA exceeds max size ({MAX_IMPORT_BYTES} bytes)"));
    }
    let raw = std::str::from_utf8(bytes).map_err(|e| format!("USDA invalid UTF-8: {e}"))?;
    let trimmed = raw.trim_start_matches('\u{FEFF}').trim_start();
    if !trimmed.starts_with("#usda") {
        return Err("USDA file must start with '#usda'".into());
    }
    let clean = strip_usda_comments(trimmed);

    // Parse layer metadata header `(...)` before first `def` if present.
    let mut unit = Unit::Centimeter; // OpenUSD default metersPerUnit = 0.01 (cm)
    let mut is_yup = true; // OpenUSD default upAxis = "Y"
    let first_def = clean.find("def ").unwrap_or(clean.len());
    if let Some(lp) = clean[..first_def].find('(') {
        if let Some(rp) = find_matching_delim(&clean, lp, b'(', b')') {
            let meta = &clean[lp + 1..rp];
            if let Some(pos) = meta.find("metersPerUnit") {
                if let Some(eq) = meta[pos..].find('=') {
                    let nums = parse_numbers(&meta[pos + eq + 1..]);
                    if let Some(&mpu) = nums.first() {
                        if mpu > 0.0 {
                            unit = unit_from_meters(mpu);
                        }
                    }
                }
            }
            if let Some(pos) = meta.find("upAxis") {
                if let Some(q1) = meta[pos..].find('"') {
                    let rest = &meta[pos + q1 + 1..];
                    if let Some(q2) = rest.find('"') {
                        is_yup = !rest[..q2].eq_ignore_ascii_case("Z");
                    }
                }
            }
        }
    }

    let mut ctx = UsdParseCtx {
        is_yup,
        parts: Vec::new(),
        used_names: UsedNames::new(),
        total_faces: 0,
        materials: HashMap::new(),
        bindings: Vec::new(),
    };
    let root = UsdPlace { xf: mat4_identity(), path: Some(String::new()), material: None };
    parse_usda_block(&clean, &root, 0, &mut ctx)?;
    bind_usd_materials(&mut ctx);
    if ctx.parts.is_empty() {
        return Err("USDA contained no valid Mesh prims".into());
    }
    Ok((unit, is_yup, ctx.parts))
}

/// Import an OpenUSD ASCII (`.usda`) file merged into a single `PolyMesh`.
pub fn read_usda_bytes(bytes: &[u8]) -> Result<PolyMesh, String> {
    let (_, _, parts) = read_usda_parts(bytes)?;
    let mut iter = parts.into_iter();
    let (_, mut merged) = iter
        .next()
        .ok_or_else(|| "USDA contained no valid Mesh prims".to_string())?;
    for (_, part) in iter {
        merged.append_mesh(&part);
    }
    Ok(merged)
}

/// Import an Apple `.usdz` archive containing a `.usda` layer.
pub fn read_usdz_parts(bytes: &[u8]) -> Result<(Unit, bool, super::NamedParts), String> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!("USDZ exceeds max size ({MAX_IMPORT_BYTES} bytes)"));
    }
    let entries = read_zip_entries(bytes, MAX_IMPORT_BYTES.saturating_mul(2))?;
    if let Some((_, data)) = entries
        .iter()
        .find(|(n, _)| n.to_ascii_lowercase().ends_with(".usda"))
    {
        return read_usda_parts(data);
    }
    if entries.iter().any(|(n, _)| {
        n.to_ascii_lowercase().ends_with(".usdc") || n.to_ascii_lowercase().ends_with(".usd")
    }) {
        return Err(
            "USDZ contains a binary Crate (.usdc) layer; convert it to ASCII first with `usdcat in.usdz -o out.usda`"
                .into(),
        );
    }
    Err("USDZ archive does not contain a .usda layer".into())
}

/// Import an Apple `.usdz` archive merged into a single `PolyMesh`.
pub fn read_usdz_bytes(bytes: &[u8]) -> Result<PolyMesh, String> {
    let (_, _, parts) = read_usdz_parts(bytes)?;
    let mut iter = parts.into_iter();
    let (_, mut merged) = iter
        .next()
        .ok_or_else(|| "USDZ contained no valid Mesh prims".to_string())?;
    for (_, part) in iter {
        merged.append_mesh(&part);
    }
    Ok(merged)
}
