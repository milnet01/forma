//! INV-7 (unknown material key, keep without UVs) and INV-8 (format by signature, size
//! limit), through the real binary so exit codes and "no file written" are checked too.

mod common;

use common::*;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn eval(dir: &Path, script: &str, set: &str, extra: &[&str]) -> Output {
    std::fs::write(dir.join("set.json"), set).expect("write set");
    std::fs::write(dir.join("a.sculta"), script).expect("write script");
    Command::new(env!("CARGO_BIN_EXE_sculta-texture"))
        .current_dir(dir)
        .args(["eval", "--textures", "set.json", "--out", "a.glb"])
        .args(extra)
        .arg("a.sculta")
        .stdin(Stdio::null())
        .output()
        .expect("binary runs")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn copy_fixture(dir: &Path, name: &str) {
    std::fs::copy(fixture(name), dir.join(name)).expect("copy fixture");
}

#[test]
fn unknown_material_key_names_both_and_writes_nothing() {
    let dir = scratch("err-key");
    copy_fixture(&dir, "base.png");
    let o = eval(
        &dir,
        r#"a = box(1,1,1) | mat("stone")"#,
        r#"{"materials":{"stoen":{"base":"base.png"}}}"#,
        &[],
    );
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("'stoen'") && stderr(&o).contains("stone"),
        "{}",
        stderr(&o)
    );
    assert!(!dir.join("a.glb").exists());
}

#[test]
fn keep_without_uvs_fails() {
    let dir = scratch("err-keep");
    copy_fixture(&dir, "base.png");
    let o = eval(
        &dir,
        r#"a = box(1,1,1) | mat("stone")"#,
        r#"{"materials":{"stone":{"base":"base.png","project":"keep"}}}"#,
        &[],
    );
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("'stone'") && stderr(&o).contains("unwrap()"),
        "{}",
        stderr(&o)
    );
    assert!(!dir.join("a.glb").exists());
}

#[test]
fn a_gif_named_png_is_refused() {
    let dir = scratch("err-gif");
    std::fs::write(dir.join("x.png"), b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").expect("gif");
    let o = eval(
        &dir,
        r#"a = box(1,1,1) | mat("stone")"#,
        r#"{"materials":{"stone":{"base":"x.png"}}}"#,
        &[],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("not a PNG or JPEG"), "{}", stderr(&o));
    assert!(!dir.join("a.glb").exists());
}

#[test]
fn an_image_over_32_mib_is_refused() {
    let dir = scratch("err-big");
    let mut big = std::fs::read(fixture("base.png")).expect("fixture");
    big.resize(33 * 1024 * 1024, 0);
    std::fs::write(dir.join("big.png"), &big).expect("big");
    let o = eval(
        &dir,
        r#"a = box(1,1,1) | mat("stone")"#,
        r#"{"materials":{"stone":{"base":"big.png"}}}"#,
        &[],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("32 MiB"), "{}", stderr(&o));
    assert!(!dir.join("a.glb").exists());
}

#[test]
fn a_non_glb_out_is_a_usage_error() {
    let dir = scratch("err-ext");
    std::fs::write(dir.join("set.json"), "{}").expect("set");
    let o = Command::new(env!("CARGO_BIN_EXE_sculta-texture"))
        .current_dir(&dir)
        .args(["eval", "--textures", "set.json", "--out", "a.obj", "-"])
        .stdin(Stdio::null())
        .output()
        .expect("runs");
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("core sculta"), "{}", stderr(&o));
}

#[test]
fn a_switch_given_a_value_is_a_usage_error() {
    let dir = scratch("err-switch");
    let o = eval(&dir, r#"a = box(1,1,1)"#, "{}", &["--scene=false"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("--scene takes no value"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn an_mcp_argument_of_the_wrong_type_is_refused() {
    let req = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "texture_eval",
        "arguments": { "code": "a = box(1,1,1)", "textures": {}, "out": ["a.glb"], "strict": "false" }
    }});
    let reply =
        sculta_texture::mcp::handle_jsonrpc_value(&req, &Default::default()).expect("a reply");
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("'strict' has the wrong type"), "{text}");
}

#[test]
fn an_empty_or_missing_root_is_a_usage_error() {
    let dir = scratch("err-root");
    let missing = dir.join("no-such-folder");
    let missing = missing.to_str().expect("utf-8 path");
    for o in [
        eval(&dir, "a = box(1,1,1)", "{}", &["--root="]),
        eval(&dir, "a = box(1,1,1)", "{}", &["--root", missing]),
        Command::new(env!("CARGO_BIN_EXE_sculta-texture"))
            .args(["--mcp", "--root="])
            .stdin(Stdio::null())
            .output()
            .expect("runs"),
        Command::new(env!("CARGO_BIN_EXE_sculta-texture"))
            .args(["--mcp", "--root", missing])
            .stdin(Stdio::null())
            .output()
            .expect("runs"),
    ] {
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert!(stderr(&o).contains("is not a folder"), "{}", stderr(&o));
    }
}

#[test]
fn a_strict_failure_exits_3() {
    let dir = scratch("err-strict");
    let o = eval(&dir, "a = box(1,1,1) | cut(box(2,2,2))", "{}", &[]);
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));
    assert!(!dir.join("a.glb").exists());
}

/// 489 copies of a 2,048-face sphere are 1,001,472 faces once the preview unpacks them.
/// The GLB alone keeps them shared.
#[test]
fn a_preview_that_unpacks_past_the_scene_budget_is_refused() {
    let dir = scratch("err-budget");
    copy_fixture(&dir, "base.png");
    let script = r#"_s = sphere(1, segs=64) | mat("stone")
inst(_s, at=[(i * 3, 0, 0) for i in range(489)])"#;
    let set = r#"{"materials":{"stone":{"base":"base.png"}}}"#;
    let o = eval(&dir, script, set, &["--scene", "--render", "a.png"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("1001472 faces, exceeding safety budget (1000000)"),
        "{}",
        stderr(&o)
    );
    assert!(!dir.join("a.glb").exists() && !dir.join("a.png").exists());

    let o = eval(&dir, script, set, &["--scene"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
}
