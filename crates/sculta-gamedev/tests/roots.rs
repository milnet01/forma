//! With `--root`, no command and no MCP tool reads or writes outside the folder.
#![allow(clippy::unwrap_used, reason = "a failed setup step should stop the test")]

use sculta_gamedev::{mcp, Files};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BOX: &str = "p = box(1, 1, 1)";

/// `<name>/root` to allow and `<name>/outside` to refuse, each with `in.sculta`, `in.stl` and `trim.json`.
fn folders(name: &str) -> (PathBuf, PathBuf) {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&base);
    let (root, outside) = (base.join("root"), base.join("outside"));
    for dir in [&root, &outside] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("in.sculta"), BOX).unwrap();
        std::fs::write(dir.join("in.stl"), "solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid s\n").unwrap();
        let trim = serde_json::to_string(&sculta_gamedev::TrimSheetLayout::ultimate_preset()).unwrap();
        std::fs::write(dir.join("trim.json"), trim).unwrap();
    }
    (root, outside)
}

fn files_under(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sculta-gamedev"))
        .args(args)
        .arg("--root")
        .arg(root)
        .env_remove("SCULTA_MCP_ROOT")
        .output()
        .unwrap()
}

#[test]
fn every_command_stays_inside_the_root() {
    let (root, outside) = folders("gamedev_cli_roots");
    let at = |dir: &Path, file: &str| dir.join(file).to_str().unwrap().to_string();
    let load_outside = format!("p = load(\"{}\")", at(&outside, "in.stl"));
    let (ok_in, bad_in) = (at(&root, "in.sculta"), at(&outside, "in.sculta"));
    let (ok_out, bad_out) = (at(&root, "o.glb"), at(&outside, "o.glb"));
    let (ok_dir, bad_dir) = (at(&root, "new"), at(&outside, "new"));
    let bad_trim = at(&outside, "trim.json");
    let outside_dir = outside.to_str().unwrap();
    let refused: &[&[&str]] = &[
        &["check", &bad_in],
        &["check", &load_outside],
        &["compile", &bad_in, "--out", &ok_out],
        &["compile", &ok_in, "--out", &bad_out],
        &["compile", &ok_in, "--out", &ok_out, "--tscn", &bad_out],
        &["compile", &ok_in, "--out", &ok_out, "--manifest", &bad_out],
        &["compile", &ok_in, "--out", &ok_out, "--trim-sheet", &bad_trim],
        &["lods", &ok_in, "--out", &bad_out],
        &["collider", &ok_in, "--out", &bad_out],
        &["batch", &ok_in, "--out-dir", &bad_dir],
        &["batch", outside_dir, "--out-dir", &ok_dir],
        &["split", &ok_in, "--out-dir", &bad_dir],
        &["split", &ok_in, "--out-dir", &ok_dir, "--trim-sheet", &bad_trim],
    ];
    let before = files_under(&outside);
    for args in refused {
        let out = run(&root, args);
        assert!(!out.status.success(), "{args:?} was allowed");
        let text = [out.stderr, out.stdout].concat();
        // A batch reports a failed file in its JSON or count, not on stderr.
        if args[0] != "batch" {
            let text = String::from_utf8_lossy(&text);
            assert!(text.contains("--root") || text.contains("root"), "{args:?}: {text}");
        }
        assert_eq!(files_under(&outside), before, "{args:?} wrote outside");
    }
    for args in [
        &["check", ok_in.as_str()][..],
        &["compile", &ok_in, "--out", &ok_out],
        &["batch", &ok_in, "--out-dir", &ok_dir],
        &["split", &ok_in, "--out-dir", &ok_dir],
    ] {
        let out = run(&root, args);
        let code = out.status.code();
        assert!(code == Some(0) || (args[0] == "check" && code == Some(3)), "{args:?}: {out:?}");
    }
    assert!(root.join("o.glb").is_file());
}

#[test]
fn every_mcp_tool_stays_inside_the_root() {
    let (root, outside) = folders("gamedev_mcp_roots");
    let files = Files::within(std::slice::from_ref(&root));
    let call = |tool: &str, args: Value| {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": args}});
        let reply = mcp::handle_request(&request, &files).unwrap();
        let text = reply["result"]["content"][0]["text"].as_str().unwrap().to_string();
        (reply["result"]["isError"].as_bool().unwrap(), text)
    };
    let (bad_in, bad_out) = (outside.join("in.sculta"), outside.join("o.glb"));
    let ok_out = root.join("o.glb");
    let before = files_under(&outside);
    for (tool, args) in [
        ("gamedev_check", json!({"input": bad_in})),
        ("gamedev_check", json!({"input": format!("p = load({:?})", outside.join("in.stl"))})),
        ("gamedev_compile", json!({"input": bad_in, "out": ok_out})),
        ("gamedev_compile", json!({"input": BOX, "out": bad_out})),
        ("gamedev_compile", json!({"input": BOX, "out": ok_out, "tscn_out": bad_out})),
        ("gamedev_compile", json!({"input": BOX, "out": ok_out, "manifest_out": bad_out})),
        ("gamedev_compile", json!({"input": BOX, "out": ok_out, "uv0_mode": "trim_sheet", "trim_sheet": outside.join("trim.json")})),
        ("gamedev_compile", json!({"input": BOX, "out": outside.join("kit"), "split_parts": true})),
        ("gamedev_lods", json!({"input": BOX, "out": bad_out})),
        ("gamedev_collider", json!({"input": BOX, "out": bad_out})),
    ] {
        let (is_error, text) = call(tool, args.clone());
        assert!(is_error && text.contains("root"), "{tool} {args}: {text}");
        assert_eq!(files_under(&outside), before, "{tool} {args} wrote outside");
    }
    let (is_error, text) = call("gamedev_compile", json!({"input": BOX, "out": ok_out}));
    assert!(!is_error, "{text}");
}

#[test]
fn outputs_of_one_name_do_not_replace_each_other() {
    let (root, _) = folders("gamedev_same_names");
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/in.sculta"), "p = sphere(1)").unwrap();
    let (a, b, out) = (root.join("in.sculta"), root.join("sub/in.sculta"), root.join("out"));
    let done = run(&root, &["batch", a.to_str().unwrap(), b.to_str().unwrap(), "--out-dir", out.to_str().unwrap()]);
    assert!(done.status.success(), "{done:?}");
    assert!(out.join("in.glb").is_file() && out.join("in_2.glb").is_file());
}

#[test]
fn a_missing_file_is_named() {
    let (root, _) = folders("gamedev_missing");
    let missing = root.join("nothing.glb");
    let out = run(&root, &["check", missing.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("nothing.glb") && text.contains("No such file"), "{text}");
}

#[test]
fn a_malformed_request_is_answered() {
    for bad in [json!(null), json!([]), json!({}), json!({"jsonrpc": "1.0", "id": 7, "method": "ping"})] {
        let reply = mcp::handle_request(&bad, &Files::default()).unwrap();
        assert_eq!(reply["error"]["code"], -32600, "{bad}");
        assert_eq!(reply["id"], bad.get("id").cloned().unwrap_or(Value::Null));
    }
}
