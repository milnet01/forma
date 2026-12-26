//! The `sculta-recipes` command: what it writes, and what it refuses.
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PLAIN: &str = "size 64 tile\nbase = #804020\nheight = fbm(pos*8)";

/// A new empty folder holding `recipes` as files.
fn folder(name: &str, recipes: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in recipes {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sculta-recipes"))
        .args(args)
        .current_dir(dir)
        .env_remove("SCULTA_MCP_ROOT")
        .output()
        .unwrap()
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let done = run(dir, args);
    assert!(done.status.success(), "{args:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8(done.stdout).unwrap()
}

fn refused(dir: &Path, args: &[&str]) -> String {
    let done = run(dir, args);
    assert!(!done.status.success(), "{args:?} was accepted");
    String::from_utf8(done.stderr).unwrap()
}

fn set(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("out/set.json")).unwrap()).unwrap()
}

#[test]
fn every_shipped_recipe_makes_a_set_the_other_tools_take() {
    let dir = folder("recipes_shipped", &[]);
    let recipes = Path::new(env!("CARGO_MANIFEST_DIR")).join("recipes");
    let mut files: Vec<String> = std::fs::read_dir(recipes)
        .unwrap()
        .map(|e| e.unwrap().path().to_str().unwrap().to_string())
        .collect();
    files.sort();
    let mut args = vec!["bake", "--out", "out", "--size", "64"];
    args.extend(files.iter().map(String::as_str));
    let said = ok(&dir, &args);
    // Oak's library snaps a frequency so that the picture repeats, and says so.
    assert!(said.lines().all(|l| !l.contains("WARN") || l.contains("to repeat")), "{said}");
    let set = sculta_texture::texset::TextureSet::from_value(&set(&dir), &dir.join("out")).unwrap();
    assert_eq!(set.materials.len(), files.len());
    for path in set.image_paths() {
        let png = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        assert_eq!(png.read_info().unwrap().info().size(), (64, 64), "{}", path.display());
    }
}

#[test]
fn every_example_in_the_language_pages_works() {
    for page in [sculta_recipes::SPEC, sculta_recipes::SPEC_NATURE] {
        for block in page.split("```").skip(1).step_by(2) {
            let mut source = block.to_string();
            if !source.contains("size ") {
                source.insert_str(0, "size 64 tile");
            }
            if !source.contains("base =") {
                source.push_str("base = #888");
            }
            let checked = sculta_recipes::check(&source).unwrap_or_else(|e| panic!("{e}\n{source}"));
            assert!(checked.tile && checked.warnings.iter().all(|w| w.contains("repeat")), "{checked}\n{source}");
        }
    }
}

#[test]
fn a_set_keeps_what_was_written_by_hand() {
    let dir = folder("recipes_kept", &[("a.ftex", PLAIN), ("b.ftex", PLAIN)]);
    ok(&dir, &["bake", "a.ftex", "--out", "mm", "--unit", "mm"]);
    assert!(std::fs::read_to_string(dir.join("mm/set.json")).unwrap().contains("500.0"));
    ok(&dir, &["bake", "a.ftex", "b.ftex", "--out", "out"]);
    assert_eq!(set(&dir)["materials"]["a"]["tile"], json!(0.5));
    let mut edited = set(&dir);
    edited["materials"]["a"]["tile"] = json!(20);
    edited["materials"]["a"]["project"] = json!("cylinder");
    std::fs::write(dir.join("out/set.json"), edited.to_string()).unwrap();
    std::fs::write(dir.join("a.ftex"), format!("{PLAIN}\nalpha = step(0.5, uv.x)\nemit = #ff0000")).unwrap();
    ok(&dir, &["bake", "a.ftex", "--out", "out"]);
    let a = &set(&dir)["materials"]["a"];
    assert_eq!((&a["tile"], &a["project"]), (&json!(20.0), &json!("cylinder")));
    assert_eq!((&a["alpha"]["mode"], &a["emissive"]), (&json!("mask"), &json!("a_emissive.png")));
    assert_eq!(set(&dir)["materials"]["b"], edited["materials"]["b"]);
    // A map the recipe no longer makes leaves the set.
    std::fs::write(dir.join("a.ftex"), PLAIN).unwrap();
    ok(&dir, &["bake", "a.ftex", "--out", "out", "--tile", "30"]);
    let a = &set(&dir)["materials"]["a"];
    assert!(a.get("alpha").is_none() && a.get("emissive").is_none() && a["tile"] == json!(30.0), "{a}");
}

#[test]
fn relief_depth_does_not_depend_on_the_unit() {
    let dir = folder("recipes_depth", &[("a.ftex", &format!("{PLAIN}\ndepth 5 mm"))]);
    let bumps = |args: &[&str]| {
        ok(&dir, &[&["bake", "a.ftex", "--out", "out"], args].concat());
        std::fs::read(dir.join("out/a_normal.png")).unwrap()
    };
    let millimetres = bumps(&["--tile", "250", "--unit", "mm"]);
    assert_eq!(millimetres, bumps(&["--tile", "0.25", "--unit", "m"]));
    assert_ne!(millimetres, bumps(&["--tile", "1", "--unit", "m"]));
}

#[test]
fn a_refused_recipe_writes_nothing() {
    let dir = folder(
        "recipes_refused",
        &[("good.ftex", PLAIN), ("shape.ftex", "base = rgb(edge)"), ("big.ftex", "size 8192 tile\nbase = #fff")],
    );
    for (recipe, why) in [("shape.ftex", "shape of a model"), ("big.ftex", "at most 4096")] {
        let said = refused(&dir, &["bake", "good.ftex", recipe, "--out", "out"]);
        assert!(said.contains(why), "{said}");
    }
    assert!(refused(&dir, &["bake", "good.ftex", "good.ftex", "--out", "out"]).contains("two recipes"));
    assert!(refused(&dir, &["bake", "gone.ftex", "--out", "out"]).contains("gone.ftex"));
    assert!(refused(&dir, &["bake", "good.ftex", "--out", "out", "--set", "nope=1"]).contains("nope"));
    assert!(!dir.join("out").exists());
    std::fs::create_dir(dir.join("out")).unwrap();
    for broken in ["not json", "[]", r#"{"materials": 3}"#, r#"{"materials": {"good": 3}}"#] {
        std::fs::write(dir.join("out/set.json"), broken).unwrap();
        assert!(refused(&dir, &["bake", "good.ftex", "--out", "out"]).contains("set.json"));
        assert_eq!(std::fs::read_to_string(dir.join("out/set.json")).unwrap(), broken);
    }
}

#[test]
fn what_a_picture_cannot_show_is_said() {
    let dir = folder("recipes_warned", &[("a.ftex", "size 64\nbase = rgb(uv.x*aspect)\ncoat = 1\nemit = rgb(3)")]);
    let said = ok(&dir, &["bake", "a.ftex", "--out", "out"]);
    for part in ["`tile`", "`aspect`", "hold coat", "`emit` above 1"] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

#[test]
fn root_limits_every_read_and_write() {
    let dir = folder("recipes_root", &[("outside.ftex", PLAIN)]);
    std::fs::create_dir(dir.join("in")).unwrap();
    std::fs::write(dir.join("in/a.ftex"), PLAIN).unwrap();
    for args in [
        &["check", "outside.ftex"][..],
        &["bake", "in/a.ftex", "--out", "out"],
        &["bake", "in/a.ftex", "--out", "in/../out"],
        &["sheet", "in/a.ftex", "--out", "sheet.png"],
    ] {
        let said = refused(&dir, &[&["--root", "in"], args].concat());
        assert!(said.contains("outside the allowed"), "{said}");
    }
    assert!(!dir.join("out").exists() && !dir.join("sheet.png").exists());
    ok(&dir, &["bake", "in/a.ftex", "--out", "in/out", "--root", "in"]);
    ok(&dir, &["sheet", "in/a.ftex", "--out", "in/sheet.png", "--seeds", "1..3", "--root", "in"]);
    assert!(dir.join("in/sheet.png").exists());
}

#[test]
fn recipes_made_to_hang_or_crash_are_refused_quickly() {
    let swap = "def f(a, b) =\n  t = a\n  a = b\n  b = t\n  return a\nbase = rgb(f(1, 0))";
    let branching = "def f(a) = sel(a, f(a), f(a), f(a))\nbase = rgb(f(1))";
    let cells = "size 64 tile\nbase = rgb(hex(pos*1000000000).id)";
    let slow = "size 4096 tile\naa 4\nbase = rgb(sum(i, 0..200, sum(j, 0..15, fbm(pos*(i+j+1), oct=10))))";
    let nan = "size 64 tile\nbase = rgb(fill(rect(pos, 0^-1 - 0^-1)))";
    let dir = folder(
        "recipes_hostile",
        &[("swap.ftex", swap), ("branching.ftex", branching), ("cells.ftex", cells), ("slow.ftex", slow), ("nan.ftex", nan)],
    );
    let start = std::time::Instant::now();
    ok(&dir, &["bake", "swap.ftex", "nan.ftex", "--size", "64", "--out", "out"]);
    for recipe in ["branching.ftex", "cells.ftex", "slow.ftex"] {
        refused(&dir, &["check", recipe]);
        refused(&dir, &["bake", recipe, "--out", "out"]);
    }
    assert!(start.elapsed().as_secs() < 30);
}

#[test]
fn baking_again_keeps_the_cutoff_and_says_what_it_assumes() {
    let holed = "size 64 tile\ndepth 1 mm\nbase = #fff\nheight = uv.x\nalpha = uv.y";
    let dir = folder("recipes_again", &[("a.ftex", holed), ("A.ftex", PLAIN)]);
    ok(&dir, &["bake", "a.ftex", "--out", "out", "--tile", "60", "--unit", "mm"]);
    let path = dir.join("out/set.json");
    let set = std::fs::read_to_string(&path).unwrap().replace("0.5", "0.3");
    std::fs::write(&path, &set).unwrap();
    assert!(ok(&dir, &["bake", "a.ftex", "--out", "out"]).contains("60 metres"));
    assert!(!ok(&dir, &["bake", "a.ftex", "--out", "out", "--unit", "mm"]).contains("metres"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), set);
    assert!(refused(&dir, &["bake", "A.ftex", "--out", "out"]).contains("already has"));
}

#[test]
fn check_refuses_what_bake_refuses() {
    let dir = folder("recipes_check", &[("shape.ftex", "base = rgb(edge)"), ("big.ftex", "size 8192 tile\nbase = #fff")]);
    refused(&dir, &["check", "shape.ftex"]);
    refused(&dir, &["check", "big.ftex"]);
}
