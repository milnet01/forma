//! FORMA-0004: with `--mcp --root DIR`, every file sculta-cad reads or writes must
//! resolve inside a root: the "input" path, the "out" path, and a script's load().

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Layout {
    root: PathBuf,
    outside: PathBuf,
}

/// A root folder and an outside folder, each holding a STEP file, an STL mesh and a
/// `.sculta` script, plus a symlink inside the root that points at the outside folder.
fn layout(name: &str) -> Layout {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("sculta-cad-roots")
        .join(name);
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    let outside = base.join("outside");
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "a = box(10, 10, 10)").expect("eval box");
    let step = scene.export_scene_bytes("step").expect("export STEP");
    for dir in [&root, &outside] {
        std::fs::create_dir_all(dir).expect("create dir");
        std::fs::write(dir.join("part.step"), &step).expect("write STEP");
        scene
            .export_scene_path(&dir.join("part.stl"))
            .expect("write STL");
        std::fs::write(
            dir.join("part.sculta"),
            "w = 10 # @param 1..50\na = box(w, 10, 10)\n",
        )
        .expect("write script");
    }
    std::os::unix::fs::symlink(&outside, root.join("outdir")).expect("symlink");
    Layout { root, outside }
}

fn p(path: &Path) -> String {
    path.to_str().expect("utf-8 path").to_string()
}

/// Run `sculta-cad --mcp` with `extra` arguments, send one `tools/call` per entry and
/// return each reply's (isError, text).
fn call_all(extra: &[String], calls: &[(&str, Value)]) -> Vec<(bool, String)> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .arg("--mcp")
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sculta-cad --mcp");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        for (i, (name, args)) in calls.iter().enumerate() {
            let req = json!({
                "jsonrpc": "2.0", "id": i, "method": "tools/call",
                "params": { "name": name, "arguments": args }
            });
            writeln!(stdin, "{req}").expect("write request");
        }
    }
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let replies: Vec<(bool, String)> = stdout
        .lines()
        .map(|line| {
            let v: Value = serde_json::from_str(line).expect("JSON reply");
            let result = &v["result"];
            (
                result["isError"].as_bool().unwrap_or(true),
                result["content"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    assert_eq!(
        replies.len(),
        calls.len(),
        "one reply per call; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    replies
}

fn root_args(l: &Layout) -> Vec<String> {
    vec!["--root".into(), p(&l.root)]
}

fn assert_refused(reply: &(bool, String), what: &str) {
    assert!(reply.0, "{what}: expected an error, got {}", reply.1);
    assert!(
        reply.1.contains("outside the allowed --root"),
        "{what}: {}",
        reply.1
    );
}

#[test]
fn input_outside_root_is_refused() {
    let l = layout("input");
    let step = p(&l.outside.join("part.step"));
    let stl = p(&l.outside.join("part.stl"));
    let via_link = p(&l.root.join("outdir").join("part.step"));
    let script = p(&l.outside.join("part.sculta"));
    let replies = call_all(
        &root_args(&l),
        &[
            ("cad_inspect_step", json!({ "input": step })),
            ("cad_import_step", json!({ "input": step })),
            ("cad_cnc_check", json!({ "input": stl })),
            ("cad_probe", json!({ "input": stl, "point": [0, 0, 5] })),
            ("cad_params", json!({ "input": script })),
            ("cad_inspect_step", json!({ "input": via_link })),
        ],
    );
    let names = [
        "inspect_step",
        "import_step",
        "cnc_check",
        "probe",
        "params",
        "inspect_step via symlink",
    ];
    for (reply, what) in replies.iter().zip(names) {
        assert_refused(reply, what);
    }
}

#[test]
fn script_load_outside_root_is_refused() {
    let l = layout("load");
    let script = format!("a = load(\"{}\")", p(&l.outside.join("part.stl")));
    let replies = call_all(
        &root_args(&l),
        &[
            ("cad_cnc_check", json!({ "input": script })),
            (
                "cad_params",
                json!({ "input": script, "out": p(&l.root.join("load.stl")) }),
            ),
        ],
    );
    assert_refused(&replies[0], "cnc_check load()");
    assert_refused(&replies[1], "params load()");
}

#[test]
fn out_outside_root_is_refused_and_not_written() {
    let l = layout("out");
    let step = p(&l.root.join("part.step"));
    let script = p(&l.root.join("part.sculta"));
    let out_import = l.outside.join("import.stl");
    let out_params = l.outside.join("params.stl");
    let out_link = l.root.join("outdir").join("link.stl");
    let replies = call_all(
        &root_args(&l),
        &[
            (
                "cad_import_step",
                json!({ "input": step, "out": p(&out_import) }),
            ),
            (
                "cad_params",
                json!({ "input": script, "out": p(&out_params) }),
            ),
            (
                "cad_import_step",
                json!({ "input": step, "out": p(&out_link) }),
            ),
        ],
    );
    assert_refused(&replies[0], "import_step out");
    assert_refused(&replies[1], "params out");
    assert_refused(&replies[2], "import_step out via symlink");
    for f in [&out_import, &out_params, &out_link] {
        assert!(!f.exists(), "{} must not be written", f.display());
    }
}

#[test]
fn paths_inside_root_work() {
    let l = layout("inside");
    let out_import = l.root.join("import.stl");
    let out_params = l.root.join("params.glb");
    let load_script = format!("a = load(\"{}\")", p(&l.root.join("part.stl")));
    let replies = call_all(
        &root_args(&l),
        &[
            (
                "cad_inspect_step",
                json!({ "input": p(&l.root.join("part.step")) }),
            ),
            (
                "cad_import_step",
                json!({ "input": p(&l.root.join("part.step")), "out": p(&out_import) }),
            ),
            ("cad_cnc_check", json!({ "input": load_script })),
            (
                "cad_params",
                json!({ "input": p(&l.root.join("part.sculta")), "overrides": { "w": 20.0 }, "out": p(&out_params) }),
            ),
        ],
    );
    for (i, reply) in replies.iter().enumerate() {
        assert!(!reply.0, "call {i} failed: {}", reply.1);
    }
    assert!(out_import.exists() && out_params.exists());
}

#[test]
fn equals_form_and_bad_options() {
    let l = layout("args");
    let outside = p(&l.outside.join("part.step"));
    let replies = call_all(
        &[format!("--root={}", p(&l.root))],
        &[("cad_inspect_step", json!({ "input": outside }))],
    );
    assert_refused(&replies[0], "--root=DIR");
    for bad in [vec!["--bogus"], vec!["--root"]] {
        let status = Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
            .arg("--mcp")
            .args(&bad)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run sculta-cad");
        assert_eq!(status.code(), Some(2), "{bad:?} is a usage error");
    }
}

#[test]
fn without_root_nothing_is_limited() {
    let l = layout("open");
    let out = l.outside.join("open.stl");
    let replies = call_all(
        &[],
        &[
            (
                "cad_inspect_step",
                json!({ "input": p(&l.outside.join("part.step")) }),
            ),
            (
                "cad_import_step",
                json!({ "input": p(&l.outside.join("part.step")), "out": p(&out) }),
            ),
        ],
    );
    for (i, reply) in replies.iter().enumerate() {
        assert!(!reply.0, "call {i} failed: {}", reply.1);
    }
    assert!(out.exists());
}
