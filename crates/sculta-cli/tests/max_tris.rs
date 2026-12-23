//! `--max-tris` fails an export over its triangle budget before any file is written (FORMA-0017).

use std::path::PathBuf;
use std::process::{Command, Output};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sculta(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sculta"))
        .args(["eval", "scene.sculta"])
        .args(args)
        .current_dir(&dir.0)
        .output()
        .expect("run sculta")
}

#[test]
fn an_export_over_budget_writes_nothing() {
    let dir = Dir(std::env::temp_dir().join(format!("sculta_max_tris_{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).expect("scratch");
    // 12 + 2 triangles; the card is the last part.
    std::fs::write(dir.0.join("scene.sculta"), "crate = box(1,1,1)\nleaf = card(1,2)\n").expect("script");
    let files = ["--out", "a.glb", "--render", "a.png", "--draw", "a.svg"];
    let written = || files.iter().filter(|f| dir.0.join(f).exists()).count();

    let over = sculta(&dir, &[&files[..], &["--scene", "--max-tris", "13"]].concat());
    let stderr = String::from_utf8_lossy(&over.stderr);
    assert_eq!(over.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("14 triangles") && stderr.contains("crate 12"), "{stderr}");
    assert_eq!(written(), 0);

    let json = sculta(&dir, &["--json", "--scene", "--max-tris", "13"]);
    let reply: serde_json::Value = serde_json::from_slice(&json.stdout).expect("JSON");
    assert_eq!(reply["ok"], false);

    assert!(sculta(&dir, &["--max-tris", "2"]).status.success(), "only the last part counts without --scene");
    let fits = sculta(&dir, &[&files[..], &["--scene", "--max-tris", "14"]].concat());
    assert!(fits.status.success(), "{}", String::from_utf8_lossy(&fits.stderr));
    assert_eq!(written(), 3);

    for bad in [&["--max-tris"][..], &["--max-tris", "many"], &["--max-tris", "-5"], &["--max-tris", "--scene"]] {
        assert_eq!(sculta(&dir, bad).status.code(), Some(2), "{bad:?}");
    }
}
