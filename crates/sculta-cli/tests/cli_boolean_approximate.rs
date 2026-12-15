//! #490 through the real CLI binary: strict refuses a perturbed Boolean (exit 3, nothing written),
//! permissive keeps it and says so, lint reports it, and an exact Boolean is untouched.
use std::io::Write;
use std::process::{Command, Stdio};

const CORNER: &str = "p=box(2,2,2)|add(box(1,1,1)|rot(0,0,0.0000001),at=(1.499999,1,1.5))";
const EXACT: &str = "p=box(2,2,2)|add(box(2,2,2),at=(1,0,0))";
const CODE: &str = "SCULTA_BOOLEAN_APPROXIMATE";

fn run(args: &[&str], src: &str) -> (i32, serde_json::Value, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sculta"))
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sculta binary");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(src.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait for sculta");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let json = serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{args:?}: {e}: {stdout}"));
    (
        out.status.code().unwrap_or(-1),
        json,
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn strict_refuses_and_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("sculta490-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let out = dir.join("must-not-exist.stl");
    let (code, r, err) = run(
        &["eval", "--strict", "--json", "--out", out.to_str().expect("utf8")],
        CORNER,
    );
    assert_eq!(code, 3, "{r} {err}");
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().is_some_and(|e| e.contains(CODE)), "{r}");
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(&dir);

    let (code, r, _) = run(
        &["eval", "--dialect", "compact", "--strict", "--json"],
        "new a box 2 2 2\nadd a box 1 1 1 rot 0 0 0.0000001 @ 1.499999 1 1.5",
    );
    assert_eq!(code, 3, "{r}");
    assert!(r["error"].as_str().is_some_and(|e| e.contains(CODE)), "{r}");
}

#[test]
fn permissive_keeps_the_result_and_reports_it() {
    let (code, r, _) = run(&["eval", "--no-strict", "--json"], CORNER);
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["ok"], true);
    assert_eq!(r["boolean_approximate"], true);
    assert!(
        r["warnings"]
            .as_array()
            .is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains(CODE)))),
        "{r}"
    );

    let (code, r, _) = run(&["lint", "--no-strict", "--json"], CORNER);
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["boolean_approximate"], true);
    assert_eq!(r["clean"], false);
    assert!(
        r["findings"]
            .as_array()
            .is_some_and(|f| f.iter().any(|f| f["code"] == CODE)),
        "{r}"
    );
}

#[test]
fn exact_boolean_is_unchanged() {
    let (code, r, _) = run(&["eval", "--strict", "--json"], EXACT);
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["ok"], true);
    assert_eq!(r["boolean_approximate"], false);
    let v = r["parts"]["p"]["volume"].as_f64().expect("volume");
    assert!((v - 12.0).abs() < 1e-9, "{v}");
}
