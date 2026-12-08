//! FORMA-0004: with `--mcp --root DIR`, every file sculta-cad reads or writes must
//! resolve inside a root: the "input" path, the "out" path, and a script's load().

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Layout {
    base: PathBuf,
    root: PathBuf,
    second: PathBuf,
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
    let second = base.join("second");
    let outside = base.join("outside");
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "a = box(10, 10, 10)").expect("eval box");
    let step = scene.export_scene_bytes("step").expect("export STEP");
    for dir in [&root, &second, &outside] {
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
    Layout {
        base,
        root,
        second,
        outside,
    }
}

fn p(path: &Path) -> String {
    path.to_str().expect("utf-8 path").to_string()
}

/// Run `sculta-cad --mcp` with `extra` arguments, send one `tools/call` per entry and
/// return each reply's (isError, text).
fn call_all(extra: &[String], calls: &[(&str, Value)]) -> Vec<(bool, String)> {
    call_all_in(Path::new("."), extra, calls)
}

/// [`call_all`] with the server started in `cwd`, for relative paths.
fn call_all_in(cwd: &Path, extra: &[String], calls: &[(&str, Value)]) -> Vec<(bool, String)> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .current_dir(cwd)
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
            (
                "cad_cnc_check",
                json!({ "input": p(&l.root.join("outdir/part.stl")) }),
            ),
            (
                "cad_probe",
                json!({ "input": p(&l.root.join("outdir/part.stl")), "point": [0, 0, 5] }),
            ),
            (
                "cad_params",
                json!({ "input": p(&l.root.join("outdir/part.sculta")) }),
            ),
        ],
    );
    let names = [
        "inspect_step",
        "import_step",
        "cnc_check",
        "probe",
        "params",
        "inspect_step via symlink",
        "cnc_check via symlink",
        "probe via symlink",
        "params via symlink",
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
fn script_import_outside_root_is_refused() {
    let l = layout("import");
    let script = format!("a = import(\"{}\")", p(&l.outside.join("part.stl")));
    let replies = call_all(
        &root_args(&l),
        &[("cad_cnc_check", json!({ "input": script }))],
    );
    assert_refused(&replies[0], "cnc_check import()");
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
    let missing = p(&l.base.join("no-such-dir"));
    let a_file = p(&l.root.join("part.step"));
    for bad in [
        vec!["--bogus".to_string()],
        vec!["--root".to_string()],
        vec!["--root=".to_string()],
        vec!["--root".to_string(), missing],
        vec!["--root".to_string(), a_file],
    ] {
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
fn dangling_and_dot_dot_outs_are_refused() {
    let l = layout("dangling");
    let step = p(&l.root.join("part.step"));
    let target = l.outside.join("new.stl");
    std::os::unix::fs::symlink(&target, l.root.join("dangle.stl")).expect("symlink");
    // "missing" does not exist, so ".." cannot be resolved on disk; the path really
    // lies under outdir, which points outside the root.
    let through_missing = l
        .root
        .join("outdir")
        .join("missing")
        .join("..")
        .join("x.stl");
    let replies = call_all(
        &root_args(&l),
        &[
            (
                "cad_import_step",
                json!({ "input": step, "out": p(&l.root.join("dangle.stl")) }),
            ),
            (
                "cad_import_step",
                json!({ "input": step, "out": p(&through_missing) }),
            ),
            (
                "cad_import_step",
                json!({ "input": step, "out": p(&l.root.join("outdir/nope/../../evil.stl")) }),
            ),
        ],
    );
    assert_refused(&replies[0], "dangling symlink out");
    assert_refused(&replies[1], "'..' after a missing folder under a symlink");
    assert_refused(
        &replies[2],
        "'../..' after a missing folder under a symlink",
    );
    assert!(
        !target.exists(),
        "the write followed the link out of the root"
    );
}

#[test]
fn relative_paths_resolve_against_the_server_folder() {
    let l = layout("relative");
    let replies = call_all_in(
        &l.base,
        &["--root".into(), "root".into()],
        &[
            ("cad_inspect_step", json!({ "input": "outside/part.step" })),
            (
                "cad_inspect_step",
                json!({ "input": "root/../outside/part.step" }),
            ),
            (
                "cad_import_step",
                json!({ "input": "root/part.step", "out": "root/../outside/rel.stl" }),
            ),
            ("cad_inspect_step", json!({ "input": "root/part.step" })),
        ],
    );
    assert_refused(&replies[0], "relative input outside");
    assert_refused(&replies[1], "'..' input climbing out");
    assert_refused(&replies[2], "'..' out climbing out");
    assert!(!replies[3].0, "relative input inside: {}", replies[3].1);
    assert!(!l.outside.join("rel.stl").exists());
}

#[test]
fn a_second_root_is_allowed() {
    let l = layout("two-roots");
    let replies = call_all(
        &["--root".into(), p(&l.root), "--root".into(), p(&l.second)],
        &[
            (
                "cad_inspect_step",
                json!({ "input": p(&l.second.join("part.step")) }),
            ),
            (
                "cad_inspect_step",
                json!({ "input": p(&l.outside.join("part.step")) }),
            ),
        ],
    );
    assert!(!replies[0].0, "input in the second root: {}", replies[0].1);
    assert_refused(&replies[1], "outside both roots");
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
