//! The Blender bridge hands Blender a private temp file and passes paths as arguments (FORMA-0009).
#![cfg(target_os = "linux")]

use sculta_core::export::{read_blend_to_glb_bytes, write_blend_from_glb_bytes, write_fbx_from_glb_bytes};
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// A stand-in Blender: logs each argument, the temp folder's and file's modes, then copies the
/// `.glb` named after `--` to the `.blend` path after it.
const FAKE_BLENDER: &str = r#"#!/bin/sh
log="$(dirname "$0")/log.txt"
: > "$log"
for a in "$@"; do printf 'ARG %s\n' "$a" >> "$log"; done
while [ $# -gt 0 ] && [ "$1" != "--" ]; do shift; done
[ $# -eq 3 ] || exit 3
printf 'DIR %s\n' "$(dirname "$2")" >> "$log"
printf 'DIRMODE %s\n' "$(stat -c %a "$(dirname "$2")")" >> "$log"
printf 'FILEMODE %s\n' "$(stat -c %a "$2")" >> "$log"
case "$3" in *fail.blend) exit 1 ;; *chatty.blend) head -c 300000 /dev/zero | tr '\0' x; head -c 300000 /dev/zero | tr '\0' x >&2 ;; esac
cp "$2" "$3"
"#;

// One test, not several: each would set the process-wide BLENDER_BIN, and tests run in parallel.
#[test]
fn blend_bridge_uses_private_temp_file_and_path_arguments() {
    let work =
        std::env::temp_dir().join(format!("sculta_blend_bridge_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let fake = work.join("fake-blender.sh");
    fs::write(&fake, FAKE_BLENDER).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("BLENDER_BIN", &fake);

    // Quotes and a bracket in the name would break out of a path pasted into Python code.
    let out = work.join("out dir").join("we\"ird')(.blend");
    let glb = b"glTF fake bytes";
    write_blend_from_glb_bytes(glb, &out).expect("bridge run");

    let log = fs::read_to_string(work.join("log.txt")).unwrap();
    let args: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("ARG ")).collect();
    let field = |k: &str| {
        log.lines()
            .find_map(|l| l.strip_prefix(k))
            .unwrap_or_default()
            .to_string()
    };
    let tmp_dir = field("DIR ");
    let tmp_glb = format!("{tmp_dir}/input.glb");

    assert_eq!(args.len(), 9, "{log}");
    // --python-exit-code 1 (upstream) makes a Python error fail the run.
    assert_eq!(
        &args[..5],
        [
            "--background",
            "--factory-startup",
            "--python-exit-code",
            "1",
            "--python-expr"
        ],
        "{log}"
    );
    assert!(
        !args[5].contains(&tmp_dir) && !args[5].contains("out dir"),
        "paths pasted into Python: {}",
        args[5]
    );
    assert_eq!(
        &args[6..],
        ["--", tmp_glb.as_str(), out.to_str().unwrap()],
        "{log}"
    );
    assert_ne!(
        std::path::Path::new(&tmp_dir),
        std::env::temp_dir(),
        "temp file not in its own folder"
    );
    assert_eq!(field("DIRMODE "), "700", "{log}");
    assert_eq!(field("FILEMODE "), "600", "{log}");
    assert_eq!(fs::read(&out).unwrap(), glb);
    assert!(
        !std::path::Path::new(&tmp_dir).exists(),
        "temp folder left behind: {tmp_dir}"
    );

    // A failing Blender still leaves no temp folder behind.
    let err = write_blend_from_glb_bytes(glb, &work.join("fail.blend")).unwrap_err();
    assert!(err.contains("export failed"), "{err}");
    let log = fs::read_to_string(work.join("log.txt")).unwrap();
    let failed_dir = log.lines().find_map(|l| l.strip_prefix("DIR ")).unwrap();
    assert_ne!(failed_dir, tmp_dir, "each run gets a new temp folder");
    assert!(
        !std::path::Path::new(failed_dir).exists(),
        "temp folder left behind after a failed run: {failed_dir}"
    );

    // More messages than a pipe holds do not stop it.
    let chatty = work.join("chatty.blend");
    write_blend_from_glb_bytes(glb, &chatty).expect("a run that prints a lot");
    assert_eq!(fs::read(&chatty).unwrap(), glb);

    // .fbx export and .blend import go the same way.
    let fbx = work.join("out dir").join("we\"ird')(.fbx");
    write_fbx_from_glb_bytes(glb, &fbx).expect("fbx run");
    let log = fs::read_to_string(work.join("log.txt")).unwrap();
    let args: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("ARG ")).collect();
    assert!(!args[5].contains("out dir"), "path pasted into Python: {}", args[5]);
    assert_eq!(args[8], fbx.to_str().unwrap(), "{log}");
    assert!(log.contains("DIRMODE 700") && log.contains("FILEMODE 600"), "{log}");
    assert!(!std::path::Path::new(args[7]).parent().unwrap().exists());
    assert_eq!(fs::read(&fbx).unwrap(), glb);

    assert_eq!(read_blend_to_glb_bytes(&out).expect("blend import"), glb);
    let log = fs::read_to_string(work.join("log.txt")).unwrap();
    let args: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("ARG ")).collect();
    assert!(!args[5].contains("out dir"), "path pasted into Python: {}", args[5]);
    assert_eq!(args[7], out.to_str().unwrap(), "{log}");
    let read_dir = std::path::Path::new(args[8]).parent().unwrap();
    assert_ne!(read_dir, std::env::temp_dir(), "temp file not in its own folder");
    assert!(!read_dir.exists(), "temp folder left behind");

    fs::remove_dir_all(&work).unwrap();
}
