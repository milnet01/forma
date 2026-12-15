use std::process::Command;

fn inspect_line(name: &str, obj: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "sculta-wt-reason-{}-{name}.obj",
        std::process::id()
    ));
    std::fs::write(&path, obj).expect("write obj");
    let out = Command::new(env!("CARGO_BIN_EXE_sculta"))
        .arg("inspect")
        .arg(&path)
        .output()
        .expect("run sculta inspect");
    std::fs::remove_file(&path).expect("remove obj");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("utf-8 stdout")
        .lines()
        .nth(1)
        .expect("a part line")
        .to_string()
}

const TETRA: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\n";

#[test]
fn a_wt_bad_line_says_why() {
    // Two closed tetrahedra that share one vertex: no bad edge, one non-manifold vertex.
    let bowtie = format!(
        "{TETRA}f 2 3 4\nv -1 0 0\nv 0 -1 0\nv 0 0 -1\nf 1 5 6\nf 1 7 5\nf 1 6 7\nf 5 7 6\n"
    );
    let line = inspect_line("bowtie", &bowtie);
    assert!(line.contains(" WT=BAD NM=0 B=0 NMV=1 g=0 "), "{line}");

    // One face wound the wrong way: closed and manifold, but not consistently wound.
    let line = inspect_line("flipped", &format!("{TETRA}f 2 4 3\n"));
    assert!(line.contains(" WT=BAD NM=0 B=0 CW=BAD g=0 "), "{line}");

    // A healthy line is unchanged.
    let line = inspect_line("tetra", &format!("{TETRA}f 2 3 4\n"));
    assert!(line.contains(" WT=ok NM=0 B=0 g=0 "), "{line}");
}
