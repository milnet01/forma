use std::io::Write;
use std::process::{Command, Stdio};

fn eval_stdin(flag: &str, code: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sculta"))
        .args(["eval", flag, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sculta");
    child.stdin.take().expect("stdin").write_all(code.as_bytes()).expect("write stdin");
    let out = child.wait_with_output().expect("wait for sculta");
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[test]
fn overlapping_shells_hint_names_options_that_exist() {
    // Only mirror/array/radial take `union=`; `add()` refuses it, so the hint must not send a rattle there.
    for code in [
        "r = box(4,4,4) | cut(box(3,3,3)) | add(sphere(0.5))\n",
        "r = box(1,1,1) | array(3, step=(0.5,0,0), union=false)\n",
    ] {
        let strict = eval_stdin("--strict", code);
        assert!(
            strict.contains("(3 components overlap). Split the shells into separate parts or use union=true with mirror, array or radial."),
            "{code}{strict}"
        );
        let loose = eval_stdin("--no-strict", code);
        assert!(
            loose.contains("WARN: part 'r' has overlapping/self-intersecting shells (3 components). Split the shells into separate parts or use union=true with mirror, array or radial."),
            "{code}{loose}"
        );
    }
}
