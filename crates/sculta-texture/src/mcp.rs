//! Stateless JSON-RPC 2.0 stdio MCP server with one tool, `texture_eval` (spec §4.5).

use crate::pipeline::{self, has_extension, Failure, Request, DEFAULT_SIZE};
use crate::render::{Camera, SIZE_RANGE};
use crate::roots::Roots;
use crate::texset::TextureSet;
use sculta_core::Unit;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

pub fn tools_list_json() -> Value {
    json!([{
        "name": "texture_eval",
        "description": "Run a Sculta-Pipe script; write a textured .glb and optional .png preview. textures: {materials:{<mat name>:{base,normal,orm,emissive (image paths),project:box|cylinder|keep,tile,axis,alpha:{mode:mask,cutoff}}},decals:[{name,image,at,normal,up,size,lift,cutoff}]}. Paths relative to the server folder. Run 'sculta-texture spec' for details.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "code": { "type": "string" },
                "textures": { "type": "object" },
                "out": { "type": "array", "items": { "type": "string" } },
                "scene": { "type": "boolean" },
                "strict": { "type": "boolean" },
                "unit": { "type": "string" },
                "camera": {},
                "size": { "type": "integer" }
            },
            "required": ["code", "textures", "out"]
        }
    }])
}

/// Turn tool arguments into a request. Relative paths resolve against the working folder.
fn request_from_args(args: &Value, roots: &Roots) -> Result<Request, Failure> {
    let code = args["code"]
        .as_str()
        .ok_or_else(|| Failure::usage("'code' must be a string"))?;
    if !args["textures"].is_object() {
        return Err(Failure::usage("'textures' must be an object"));
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let textures = TextureSet::from_value(&args["textures"], &cwd).map_err(Failure::error)?;
    let outs = args["out"]
        .as_array()
        .ok_or_else(|| Failure::usage("'out' must be an array of paths"))?;
    let mut glb: Option<PathBuf> = None;
    let mut png: Option<PathBuf> = None;
    for o in outs {
        let s = o
            .as_str()
            .ok_or_else(|| Failure::usage("'out' entries must be strings"))?;
        let path = PathBuf::from(s);
        let slot = if has_extension(&path, "glb") {
            &mut glb
        } else if has_extension(&path, "png") {
            &mut png
        } else {
            return Err(Failure::usage(format!(
                "out '{s}': use one .glb and at most one .png"
            )));
        };
        if slot.replace(path).is_some() {
            return Err(Failure::usage("out: give one .glb and at most one .png"));
        }
    }
    let out = glb.ok_or_else(|| Failure::usage("out: a .glb path is required"))?;
    let unit = match optional(args, "unit", Value::as_str)? {
        Some(u) => Some(Unit::parse(u).map_err(Failure::usage)?),
        None => None,
    };
    let camera = match args.get("camera") {
        None | Some(Value::Null) => Camera::default(),
        Some(v) => Camera::from_value(v).map_err(Failure::usage)?,
    };
    let size = optional(args, "size", Value::as_u64)?.map_or(DEFAULT_SIZE, |s| {
        s.clamp(u64::from(SIZE_RANGE.0), u64::from(SIZE_RANGE.1)) as u32
    });
    Ok(Request {
        script: code.to_string(),
        textures,
        scene: optional(args, "scene", Value::as_bool)?.unwrap_or(false),
        strict: optional(args, "strict", Value::as_bool)?.unwrap_or(true),
        unit,
        out,
        render: png,
        camera,
        size,
        roots: roots.clone(),
    })
}

/// An optional argument: absent or null gives `None`; a value of the wrong type is refused
/// rather than replaced by the default, so a mistyped `"strict": "false"` cannot pass.
fn optional<'a, T>(
    args: &'a Value,
    key: &str,
    read: impl Fn(&'a Value) -> Option<T>,
) -> Result<Option<T>, Failure> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => read(v)
            .map(Some)
            .ok_or_else(|| Failure::usage(format!("'{key}' has the wrong type"))),
    }
}

fn texture_eval(args: &Value, roots: &Roots) -> Value {
    let result = request_from_args(args, roots).and_then(|req| {
        let outcome = pipeline::run(&req)?;
        pipeline::write_outputs(&req, &outcome)?;
        Ok((req, outcome))
    });
    match result {
        Ok((req, outcome)) => {
            let mut text = outcome.text;
            text.push_str(&format!(
                "\nwrote {} ({} bytes)",
                req.out.display(),
                outcome.glb.len()
            ));
            let mut content = vec![json!({ "type": "text", "text": text })];
            if let Some(png) = &outcome.png {
                content.push(
                    json!({ "type": "image", "data": base64_encode(png), "mimeType": "image/png" }),
                );
            }
            json!({ "content": content, "isError": false })
        }
        Err(f) => {
            json!({ "content": [{ "type": "text", "text": format!("ERR: {}", f.message) }], "isError": true })
        }
    }
}

pub fn handle_jsonrpc_value(req: &Value, roots: &Roots) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(error_reply(
            Value::Null,
            -32600,
            "invalid request: expected JSON object",
        ));
    };
    let id = obj.get("id").cloned()?;
    let method = obj.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "sculta-texture-mcp", "version": env!("CARGO_PKG_VERSION") }
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools_list_json() }),
        "tools/call" => {
            let params = obj.get("params").cloned().unwrap_or(Value::Null);
            let name = params["name"].as_str().unwrap_or("");
            if name != "texture_eval" {
                return Some(error_reply(id, -32602, &format!("unknown tool '{name}'")));
            }
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(v) => v.clone(),
            };
            texture_eval(&args, roots)
        }
        other => {
            return Some(error_reply(
                id,
                -32601,
                &format!("method not found: {other}"),
            ))
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error_reply(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn run_mcp_stdio(roots: &Roots) -> io::Result<()> {
    let stdin = io::stdin();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_jsonrpc_value(&req, roots),
            Err(e) => Some(error_reply(
                Value::Null,
                -32700,
                &format!("parse error: {e}"),
            )),
        };
        if let Some(reply) = reply {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn base64_encode(input: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::base64_encode;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (input, want) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
        ] {
            assert_eq!(base64_encode(input.as_bytes()), want);
        }
    }
}
