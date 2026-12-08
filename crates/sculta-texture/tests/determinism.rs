//! INV-9: the same inputs give byte-identical .glb and .png files.

mod common;

use common::*;
use std::path::Path;
use std::process::{Command, Stdio};

const SET: &str = r#"{"materials":{"stone":{"base":"base.png","normal":"normal.png","orm":"orm.png","emissive":"emissive.png"}},
 "decals":[{"name":"logo","image":"logo.jpg","at":[0,-0.5,0],"normal":[0,-1,0],"size":[0.4,0.4]},
           {"name":"cut","image":"half_alpha.png","at":[0.5,0,0],"normal":[1,0,0],"size":[0.3,0.3]}]}"#;
const SCRIPT: &str = r#"a = box(1,1,1) | mat("stone", color=(1,1,1))
b = cyl(0.3, 1, at=(2,0,0)) | mat("stone")"#;

fn run_once(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    for f in [
        "base.png",
        "normal.png",
        "orm.png",
        "emissive.png",
        "logo.jpg",
        "half_alpha.png",
    ] {
        std::fs::copy(fixture(f), dir.join(f)).expect("copy fixture");
    }
    std::fs::write(dir.join("set.json"), SET).expect("set");
    std::fs::write(dir.join("a.sculta"), SCRIPT).expect("script");
    let o = Command::new(env!("CARGO_BIN_EXE_sculta-texture"))
        .current_dir(dir)
        .args([
            "eval",
            "--scene",
            "--textures",
            "set.json",
            "--out",
            "a.glb",
            "--render",
            "a.png",
            "--size",
            "128",
            "a.sculta",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("runs");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    (
        std::fs::read(dir.join("a.glb")).expect("glb"),
        std::fs::read(dir.join("a.png")).expect("png"),
    )
}

#[test]
fn two_runs_give_identical_bytes() {
    let first = run_once(&scratch("det-1"));
    let second = run_once(&scratch("det-2"));
    assert!(first.0 == second.0, "the .glb differs between runs");
    assert!(first.1 == second.1, "the .png differs between runs");
}
