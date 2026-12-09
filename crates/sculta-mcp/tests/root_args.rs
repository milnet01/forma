//! A blank, bare or missing `--root`, or a `SCULTA_MCP_ROOT` naming no folder, must stop the
//! native server with exit 2. Each used to start it with no limit at all, or with a limit that
//! looked set but allowed nothing.

use std::process::{Command, Output, Stdio};

fn run(args: &[&str], env_root: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sculta-mcp"));
    cmd.args(args)
        .env_remove("SCULTA_MCP_ROOT")
        .env_remove("SCULTA_MCP_LOG")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(v) = env_root {
        cmd.env("SCULTA_MCP_ROOT", v);
    }
    cmd.output().expect("spawn sculta-mcp")
}

#[test]
fn bad_roots_exit_2() {
    let base = std::env::temp_dir().join(format!("sculta_mcp_root_args_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.to_str().unwrap().to_string();
    let missing = base.join("no-such-folder");
    let missing = missing.to_str().unwrap();
    let sep = if cfg!(windows) { ";" } else { ":" };
    let trailing = format!("{dir}{sep}");

    let cases: Vec<(Vec<&str>, Option<&str>, &str)> = vec![
        (vec!["--root", ""], None, "--root '' is not a folder"),
        (vec!["--root", "  "], None, "--root '' is not a folder"),
        (vec!["--root="], None, "--root '' is not a folder"),
        (vec!["--root"], None, "--root needs a folder"),
        (vec!["--root", missing], None, "no-such-folder' is not a folder"),
        // A bare --root must not swallow the next flag as its folder.
        (vec!["--root", "--log", "x.jsonl"], None, "--root '--log' is not a folder"),
        (vec![], Some(sep), "--root '' is not a folder"),
        (vec![], Some(&trailing), "--root '' is not a folder"),
        (vec!["--root", &dir, "--root="], None, "--root '' is not a folder"),
    ];
    for (args, env, message) in cases {
        let out = run(&args, env);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?} env={env:?} must exit 2: {stderr}");
        assert!(stderr.contains(message), "{args:?} env={env:?}: {stderr}");
    }

    // Still accepted: a real folder, no root at all, and an empty SCULTA_MCP_ROOT.
    for (args, env) in [
        (vec!["--root", dir.as_str()], None),
        (vec![], None),
        (vec![], Some("")),
        (vec![], Some(dir.as_str())),
    ] {
        let out = run(&args, env);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} env={env:?} must start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A SCULTA_MCP_ROOT that is not UTF-8 used to read as unset, so the server ran with
/// no limit (retrodb review, 2026-12-09).
#[cfg(unix)]
#[test]
fn a_root_variable_that_is_not_utf8_exits_2() {
    use std::os::unix::ffi::OsStrExt;
    let out = Command::new(env!("CARGO_BIN_EXE_sculta-mcp"))
        .env_remove("SCULTA_MCP_LOG")
        .env("SCULTA_MCP_ROOT", std::ffi::OsStr::from_bytes(b"/tmp/\xff"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn sculta-mcp");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("SCULTA_MCP_ROOT"), "{stderr}");
}
