use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn png_dims(path: &Path) -> (u32, u32) {
    let png = std::fs::read(path).expect("read png");
    assert_eq!(&png[1..4], b"PNG");
    assert_eq!(&png[12..16], b"IHDR");
    let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    (w, h)
}

fn render(png: &Path, size: &str, max_env: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sculta"));
    cmd.args(["eval", "--render", png.to_str().expect("utf-8 path"), "--view", "iso", "--size", size])
        .env_remove("SCULTA_MAX_RENDER_SIZE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(v) = max_env {
        cmd.env("SCULTA_MAX_RENDER_SIZE", v);
    }
    let mut child = cmd.spawn().expect("spawn sculta");
    child.stdin.as_mut().expect("piped stdin").write_all(b"b = box(1, 1, 1)\n").expect("write script");
    let out = child.wait_with_output().expect("wait for sculta");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    out
}

#[test]
fn render_size_above_old_2048_cap_is_honoured_natively() {
    let dir = std::env::temp_dir().join(format!("sculta_render_size_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("big.png");
    let out = render(&png, "2600", None);
    assert_eq!(png_dims(&png), (2600, 2600));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("WARN: render size"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clamp_warning_reaches_json_output() {
    let dir = std::env::temp_dir().join(format!("sculta_render_json_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("clamped.png");
    let mut child = Command::new(env!("CARGO_BIN_EXE_sculta"))
        .args(["eval", "--json", "--render", png.to_str().unwrap(), "--size", "512"])
        .env("SCULTA_MAX_RENDER_SIZE", "256")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sculta");
    child.stdin.as_mut().unwrap().write_all(b"b = box(1, 1, 1)\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("render size 512 clamped to 256 px"), "warning missing from JSON: {stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_size_limit_is_configurable_and_clamping_warns() {
    let dir = std::env::temp_dir().join(format!("sculta_render_clamp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("clamped.png");
    let out = render(&png, "512", Some("256"));
    assert_eq!(png_dims(&png), (256, 256));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("WARN: render size 512 clamped to 256 px"),
        "missing clamp warning: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
