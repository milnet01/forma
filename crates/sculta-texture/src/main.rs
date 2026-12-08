//! sculta-texture CLI: `eval`, `spec` and `--mcp` (spec §4.4).

use sculta_core::Unit;
use sculta_texture::pipeline::{self, Failure, Request, DEFAULT_SIZE, EXIT_USAGE};
use sculta_texture::render::{Camera, SIZE_RANGE};
use sculta_texture::roots::Roots;
use sculta_texture::texset::TextureSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process;

const USAGE: &str = "USAGE:
  sculta-texture eval [--scene] [--unit U] [--strict|--no-strict] --textures set.json
                     --out model.glb [--render preview.png] [--camera CAM] [--size PX]
                     [--root DIR]... [file|-]
  sculta-texture spec
  sculta-texture --mcp [--root DIR]...";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("eval") => match eval(&args[1..]) {
            Ok(text) => println!("{text}"),
            Err(f) => fail(&f),
        },
        Some("spec") => println!("{}", sculta_texture::SPEC),
        Some("--mcp") => {
            let roots = parse_roots(&args[1..]).unwrap_or_else(|f| fail(&f));
            if let Err(e) = sculta_texture::mcp::run_mcp_stdio(&roots) {
                eprintln!("ERR: {e}");
                process::exit(1);
            }
        }
        Some("--version" | "-V") => println!("sculta-texture {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") | None => {
            println!("sculta-texture {}\n{USAGE}", env!("CARGO_PKG_VERSION"))
        }
        Some(other) => {
            eprintln!("ERR: unknown command '{other}'\n{USAGE}");
            process::exit(EXIT_USAGE);
        }
    }
}

/// Print the failure (with the usage text on a usage error) and exit with its code.
fn fail(f: &Failure) -> ! {
    eprintln!("ERR: {}", f.message);
    if f.code == EXIT_USAGE {
        eprintln!("{USAGE}");
    }
    process::exit(f.code);
}

/// The flag's value, from `--flag=value` or the next argument; moves `i` past it.
fn take_value<'a>(
    args: &'a [String],
    i: &mut usize,
    inline: Option<&'a str>,
    flag: &str,
) -> Result<&'a str, Failure> {
    if let Some(v) = inline {
        *i += 1;
        return Ok(v);
    }
    let v = args
        .get(*i + 1)
        .ok_or_else(|| Failure::usage(format!("{flag} needs a value")))?;
    *i += 2;
    Ok(v)
}

fn parse_roots(args: &[String]) -> Result<Roots, Failure> {
    let mut raw = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split(&args[i]);
        if flag != "--root" {
            return Err(Failure::usage(format!("unknown option '{}'", args[i])));
        }
        raw.push(root_dir(take_value(args, &mut i, inline, flag)?)?);
    }
    Ok(Roots::new(&raw))
}

/// One `--root` value: an existing folder, or a usage error (exit 2).
fn root_dir(dir: &str) -> Result<PathBuf, Failure> {
    sculta_texture::roots::parse_root_dir(dir).map_err(Failure::usage)
}

fn split(arg: &str) -> (&str, Option<&str>) {
    match arg.split_once('=') {
        Some((k, v)) if k.starts_with("--") => (k, Some(v)),
        _ => (arg, None),
    }
}

fn eval(args: &[String]) -> Result<String, Failure> {
    let mut scene = false;
    let mut strict = true;
    let mut unit = None;
    let mut textures: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut render: Option<PathBuf> = None;
    let mut camera = Camera::default();
    let mut size = DEFAULT_SIZE;
    let mut roots_raw = Vec::new();
    let mut input: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split(&args[i]);
        let is_switch = matches!(flag, "--scene" | "--strict" | "--no-strict");
        if is_switch && inline.is_some() {
            return Err(Failure::usage(format!(
                "{flag} takes no value; leave it out to turn it off"
            )));
        }
        match flag {
            "--scene" => {
                scene = true;
                i += 1;
            }
            "--strict" | "--no-strict" => {
                strict = flag == "--strict";
                i += 1;
            }
            "--unit" | "-u" => {
                unit = Some(
                    Unit::parse(take_value(args, &mut i, inline, flag)?).map_err(Failure::usage)?,
                )
            }
            "--textures" => textures = Some(PathBuf::from(take_value(args, &mut i, inline, flag)?)),
            "--out" | "-o" => out = Some(PathBuf::from(take_value(args, &mut i, inline, flag)?)),
            "--render" => render = Some(PathBuf::from(take_value(args, &mut i, inline, flag)?)),
            "--camera" => {
                camera = Camera::parse(take_value(args, &mut i, inline, flag)?)
                    .map_err(Failure::usage)?
            }
            "--size" => {
                let raw = take_value(args, &mut i, inline, flag)?;
                let n: u32 = raw.parse().map_err(|_| {
                    Failure::usage(format!("--size needs a whole number, got '{raw}'"))
                })?;
                size = n.clamp(SIZE_RANGE.0, SIZE_RANGE.1);
            }
            "--root" => roots_raw.push(root_dir(take_value(args, &mut i, inline, flag)?)?),
            f if f.starts_with('-') && f != "-" => {
                return Err(Failure::usage(format!("unknown option '{f}'")))
            }
            _ => {
                if input.replace(args[i].clone()).is_some() {
                    return Err(Failure::usage("give one script file, or - for stdin"));
                }
                i += 1;
            }
        }
    }
    let roots = Roots::new(&roots_raw);
    let set_path = textures.ok_or_else(|| Failure::usage("--textures set.json is required"))?;
    let out = out.ok_or_else(|| Failure::usage("--out model.glb is required"))?;
    let script = read_script(input.as_deref(), &roots)?;
    roots
        .check(&set_path, "texture set")
        .map_err(Failure::error)?;
    let set_text = std::fs::read_to_string(&set_path).map_err(|e| {
        Failure::error(format!(
            "cannot read texture set '{}': {e}",
            set_path.display()
        ))
    })?;
    let set_json = serde_json::from_str(&set_text).map_err(|e| {
        Failure::error(format!(
            "texture set '{}': bad JSON: {e}",
            set_path.display()
        ))
    })?;
    let base_dir = set_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let textures = TextureSet::from_value(&set_json, &base_dir).map_err(Failure::error)?;
    let req = Request {
        script,
        textures,
        scene,
        strict,
        unit,
        out,
        render,
        camera,
        size,
        roots,
    };
    let outcome = pipeline::run(&req)?;
    pipeline::write_outputs(&req, &outcome)?;
    Ok(outcome.text)
}

fn read_script(input: Option<&str>, roots: &Roots) -> Result<String, Failure> {
    match input {
        None | Some("-") => {
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| Failure::error(format!("cannot read stdin: {e}")))?;
            Ok(s)
        }
        Some(path) => {
            roots
                .check(Path::new(path), "script")
                .map_err(Failure::error)?;
            std::fs::read_to_string(path)
                .map_err(|e| Failure::error(format!("cannot read '{path}': {e}")))
        }
    }
}
