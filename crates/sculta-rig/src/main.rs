//! The `sculta-rig` command.

use sculta_core::fs_roots;
use sculta_core::roots::Roots;
use sculta_rig::glb::{self, Glb};
use sculta_rig::rig::Rig;
use sculta_rig::{check, diff, view, Moment, View};
use std::path::Path;
use std::process::ExitCode;

const HELP: &str = "\
sculta-rig: look at, compare and check .glb files that hold a skeleton and animation

  sculta-rig clips <file.glb>
      The animation clips: name, length and how many channels move.
  sculta-rig view <file.glb> --out <picture.png>
      Draw the file, at rest or in a clip.
      --clip <name>       With --time <seconds>, one moment; with --frames <n>, 2 to 64 moments
                          side by side (default: 8 frames)
      --from <side>       front, back, left, right, top, or degrees around (default: 30)
      --show <a,b>        Only these mesh nodes
      --size <px>         Pixels a side for each frame (default: 512, or 256 in a strip)
  sculta-rig diff <a.glb> <b.glb> [--clips]
      What differs between the meshes and their materials, or with --clips between the
      animations. The contents of pictures are not compared.
      Exit code 1 when something does.
  sculta-rig check <file.glb> [--against <older.glb>]
      Faults of each mesh. With --against, exit code 1 when a fault grew.

  --root <dir>            With any command: read and write only inside this folder. Can be repeated.
                          SCULTA_MCP_ROOT does the same.

Exit code 2 is an error.
";

/// Take `name VALUE` out of `args`.
fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    let Some(i) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    if i + 1 >= args.len() {
        return Err(format!("{name} needs a value"));
    }
    let value = args.remove(i + 1);
    args.remove(i);
    if args.iter().any(|a| a == name) {
        return Err(format!("{name} is given twice"));
    }
    Ok(Some(value))
}

fn number<T: std::str::FromStr>(value: Option<String>, name: &str) -> Result<Option<T>, String> {
    value.map(|v| v.parse().map_err(|_| format!("{name} needs a number, got '{v}'"))).transpose()
}

/// The `N` files left in `args` once the options are taken out.
fn files<const N: usize>(args: Vec<String>) -> Result<[String; N], String> {
    if let Some(unknown) = args.iter().find(|a| a.starts_with('-')) {
        return Err(format!("unknown option '{unknown}'; see sculta-rig --help"));
    }
    args.try_into().map_err(|got: Vec<String>| format!("give {N} .glb file(s), got {}", got.len()))
}

fn read(path: &str, roots: &Roots) -> Result<Glb, String> {
    roots.check(Path::new(path), "input")?;
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read '{path}': {e}"))?;
    glb::parse(&bytes).map_err(|e| format!("{path}: {e}"))
}

fn clips(args: Vec<String>, roots: &Roots) -> Result<bool, String> {
    let [path] = files(args)?;
    let rig = Rig::new(&read(&path, roots)?)?;
    if rig.clips.is_empty() {
        println!("no clips");
    }
    for c in &rig.clips {
        println!("{}: {:.3} s, {} channels", c.name, c.t1 - c.t0, c.channels());
    }
    Ok(true)
}

fn draw(mut args: Vec<String>, roots: &Roots) -> Result<bool, String> {
    let out = option(&mut args, "--out")?.ok_or("view needs --out")?;
    let clip = option(&mut args, "--clip")?;
    let time: Option<f64> = number(option(&mut args, "--time")?, "--time")?;
    let frames: Option<usize> = number(option(&mut args, "--frames")?, "--frames")?;
    let from = option(&mut args, "--from")?.unwrap_or_else(|| "30".into());
    let show: Vec<String> =
        option(&mut args, "--show")?.map(|s| s.split(',').map(String::from).collect()).unwrap_or_default();
    let size: Option<usize> = number(option(&mut args, "--size")?, "--size")?;
    let [path] = files(args)?;
    let moment = match (&clip, time, frames) {
        (None, None, None) => Moment::Rest,
        (None, ..) => return Err("--time and --frames need --clip".into()),
        (Some(_), Some(_), Some(_)) => return Err("give --time or --frames, not both".into()),
        (Some(c), Some(t), None) => Moment::At(c, t),
        (Some(c), None, n) => Moment::Strip(c, n.unwrap_or(8)),
    };
    let (yaw, pitch) = match from.as_str() {
        "front" => (0.0, 0.0),
        "right" => (-90.0, 0.0),
        "back" => (180.0, 0.0),
        "left" => (90.0, 0.0),
        "top" => (0.0, 90.0),
        degrees => match degrees.parse::<f32>() {
            Ok(d) if d.is_finite() => (d, 15.0),
            _ => return Err(format!("--from needs front, back, left, right, top or degrees, got '{from}'")),
        },
    };
    if !Path::new(&out).extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(format!("the picture '{out}' must end in .png"));
    }
    roots.check(Path::new(&out), "output")?;
    let strip = matches!(moment, Moment::Strip(..));
    let size = size.unwrap_or(if strip { 256 } else { 512 });
    let same = |a: &str, b: &str| std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b));
    if same(&path, &out) {
        return Err(format!("the picture '{out}' would replace the file it is drawn from"));
    }
    let g = read(&path, roots)?;
    let picture = view(&g, &View { moment, show: &show, yaw, pitch, size })?;
    std::fs::write(&out, picture.png()?).map_err(|e| format!("cannot write '{out}': {e}"))?;
    println!("picture: {out} ({}x{})", picture.width, picture.height);
    for note in g.notes() {
        eprintln!("warning: not shown: {note}");
    }
    Ok(true)
}

fn compare(mut args: Vec<String>, roots: &Roots) -> Result<bool, String> {
    let count = args.len();
    args.retain(|a| a != "--clips");
    let clips = args.len() < count;
    let [a, b] = files(args)?;
    let (a, b) = (read(&a, roots)?, read(&b, roots)?);
    let lines = if clips { diff::compare_clips(&a, &b)? } else { diff::compare_meshes(&a, &b)? };
    println!("{}", if lines.is_empty() { "same".into() } else { lines.join("\n") });
    Ok(lines.is_empty())
}

fn inspect(mut args: Vec<String>, roots: &Roots) -> Result<bool, String> {
    let against = option(&mut args, "--against")?;
    let [path] = files(args)?;
    let rig = Rig::new(&read(&path, roots)?)?;
    let before = against.map(|p| Rig::new(&read(&p, roots)?)).transpose()?;
    let (lines, fine) = check::check(&rig, before.as_ref())?;
    println!("{}", lines.join("\n"));
    Ok(fine)
}

/// Take every `--root DIR` out of `args`, whichever command it follows.
fn take_roots(args: &mut Vec<String>) -> Result<Roots, String> {
    let dirs = fs_roots::parse_roots_from(args.iter(), fs_roots::root_env()?)?;
    let mut value_follows = false;
    args.retain(|a| {
        let is_root = std::mem::take(&mut value_follows) || a == "--root" || a.starts_with("--root=");
        value_follows = a == "--root";
        !is_root
    });
    Ok(Roots::new(&dirs))
}

/// `false` when a comparison found a difference.
fn run(mut args: Vec<String>) -> Result<bool, String> {
    let roots = take_roots(&mut args)?;
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print!("{HELP}");
        return Ok(true);
    }
    let command = args.remove(0);
    match command.as_str() {
        "-V" | "--version" => {
            println!("sculta-rig {}", env!("CARGO_PKG_VERSION"));
            Ok(true)
        }
        "clips" => clips(args, &roots),
        "view" => draw(args, &roots),
        "diff" => compare(args, &roots),
        "check" => inspect(args, &roots),
        other => Err(format!("unknown command '{other}'; see sculta-rig --help")),
    }
}

fn main() -> ExitCode {
    let args: Result<Vec<String>, _> = std::env::args_os().skip(1).map(std::ffi::OsString::into_string).collect();
    let args = args.map_err(|a| format!("'{}' is not readable text", a.to_string_lossy()));
    match args.and_then(run) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
