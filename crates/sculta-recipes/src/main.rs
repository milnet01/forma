//! The `sculta-recipes` command.

use sculta_core::fs_roots;
use sculta_core::roots::Roots;
use sculta_core::units::Unit;
use sculta_recipes::{bake, sheet, BakeOptions, Material, Value, SPEC, SPEC_MORE, SPEC_NATURE};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
sculta-recipes: the pictures of a material from a short text recipe (.ftex)

  sculta-recipes bake <recipe.ftex>... --out <dir>
      Write each recipe's pictures, and a set.json for sculta-texture and sculta-gamedev.
      The material is named after the file.
      --tile <n>          Size of one repeat, in the model's unit (default: what the set says,
                          or half a metre)
      --unit <unit>       The model's unit: um, mm, cm, m, in or ft (default: m)
      --size <px>         Picture side, 16 to 4096 (default: the recipe's own, or up
                          to 2048 where its text would be too small to read)
      --seed <n>          Which variant (default: 1)
      --set <name=value>  Change a `param` of the recipe; can be repeated
  sculta-recipes sheet <recipe.ftex> --out <sheet.png>
      One picture showing several variants side by side.
      --seeds <list>      1..9 or 1,4,7 (default: 1..9)
      --set <name=value>  As above
  sculta-recipes check <recipe.ftex>...
      Look for mistakes and list the params. Writes nothing.
  sculta-recipes spec [more|nature]
      Print the recipe language; shapes and text; recipes for natural materials.

  --root <dir>            With any command: read and write only inside this folder. Can be repeated.
                          SCULTA_MCP_ROOT does the same.
";

struct Args {
    files: Vec<PathBuf>,
    out: Option<PathBuf>,
    seeds: Vec<u32>,
    bake: BakeOptions,
}

fn parse_seeds(text: &str) -> Option<Vec<u32>> {
    if let Some((a, b)) = text.split_once("..") {
        let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
        return (a <= b && b - a < 1000).then(|| (a..=b).collect());
    }
    text.split(',').map(|s| s.trim().parse().ok()).collect()
}

/// Read the options after the command. `allowed` are the ones this command takes.
fn parse_args(args: &[String], allowed: &[&str]) -> Result<Args, String> {
    let mut parsed =
        Args { files: Vec::new(), out: None, seeds: (1..=9).collect(), bake: BakeOptions::default() };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if !arg.starts_with('-') {
            parsed.files.push(PathBuf::from(arg));
            continue;
        }
        if !allowed.contains(&arg.as_str()) {
            return Err(format!("unknown option '{arg}'; see sculta-recipes --help"));
        }
        let value = it.next().ok_or_else(|| format!("{arg} needs a value"))?;
        let bad = |what: &str| format!("{arg} needs {what}, got '{value}'");
        match arg.as_str() {
            "--out" => parsed.out = Some(PathBuf::from(value)),
            "--tile" => {
                let tile = value.parse().ok().filter(|t: &f64| t.is_finite() && *t > 0.0);
                parsed.bake.tile = Some(tile.ok_or_else(|| bad("a number above 0"))?);
            }
            "--unit" => parsed.bake.unit = Some(Unit::parse(value)?),
            "--size" => {
                let size = value.parse().ok().filter(|s| (16..=4096).contains(s));
                parsed.bake.size = Some(size.ok_or_else(|| bad("16 to 4096 pixels"))?);
            }
            "--seed" => parsed.bake.seed = value.parse().map_err(|_| bad("a whole number"))?,
            "--seeds" => parsed.seeds = parse_seeds(value).ok_or_else(|| bad("a list such as 1..9 or 1,4,7"))?,
            _ => {
                let (name, v) = value.split_once('=').ok_or_else(|| bad("name=value"))?;
                parsed.bake.params.push((name.trim().to_string(), Value::Str(v.trim().to_string())));
            }
        }
    }
    Ok(parsed)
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

fn run(args: &[String], roots: &Roots) -> Result<String, String> {
    let (command, rest) = args.split_first().ok_or("give a command; see sculta-recipes --help")?;
    let read = |files: &[PathBuf]| -> Result<Vec<Material>, String> {
        if files.is_empty() {
            return Err("give a recipe file".into());
        }
        files.iter().map(|f| Material::read(f, roots)).collect()
    };
    let out = |out: &Option<PathBuf>| out.clone().ok_or_else(|| format!("{command} needs --out"));
    match command.as_str() {
        "bake" => {
            let a = parse_args(rest, &["--out", "--tile", "--unit", "--size", "--seed", "--set"])?;
            Ok(bake(&read(&a.files)?, &out(&a.out)?, &a.bake, roots)?.join("\n"))
        }
        "sheet" => {
            let a = parse_args(rest, &["--out", "--seeds", "--set"])?;
            let [material] = &read(&a.files)?[..] else {
                return Err("sheet takes one recipe".into());
            };
            let path = out(&a.out)?;
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                return Err(format!("the sheet '{}' must end in .png", path.display()));
            }
            sheet(material, &a.seeds, &a.bake.params, &path, roots)?;
            Ok(format!("sheet: {}", path.display()))
        }
        "check" => {
            let a = parse_args(rest, &["--set"])?;
            let lines: Result<Vec<_>, _> = read(&a.files)?.iter().map(|m| m.check(&a.bake.params)).collect();
            Ok(lines?.join("\n"))
        }
        "spec" => match rest {
            [] => Ok(SPEC.trim_end().into()),
            [page] if page == "more" => Ok(SPEC_MORE.trim_end().into()),
            [page] if page == "nature" => Ok(SPEC_NATURE.trim_end().into()),
            _ => Err("spec takes nothing, 'more' or 'nature'".into()),
        },
        other => Err(format!("unknown command '{other}'; see sculta-recipes --help")),
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let roots = match take_roots(&mut args) {
        Ok(roots) => roots,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("sculta-recipes {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    match run(&args, &roots) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
