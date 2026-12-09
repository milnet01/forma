//! Paths that the kernel resolves outside a --root must be refused, even when
//! collapsing ".." on paper lands inside it (retrodb review of d3fb201, 2026-12-09).
#![cfg(unix)]

use sculta_core::fs_roots::{check_inside_roots, parse_roots_from};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// A root and an outside folder, fresh for each test.
fn layout(name: &str) -> (PathBuf, PathBuf, Vec<PathBuf>) {
    let base = std::env::temp_dir().join(format!("sculta_fs_roots_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).expect("create root");
    std::fs::create_dir_all(outside.join("a").join("b")).expect("create outside");
    let roots = parse_roots_from(["--root", s(&root)], None).expect("parse root");
    (base, root, roots)
}

fn s(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

#[test]
fn a_dangling_link_whose_target_climbs_through_another_link_is_refused() {
    let (base, root, roots) = layout("link_dotdot");
    // root/outdir -> outside/a/b; root/l -> "outdir/../evil.stl", which the kernel
    // reads as outside/a/evil.stl.
    symlink(base.join("outside").join("a").join("b"), root.join("outdir")).expect("link");
    symlink("outdir/../evil.stl", root.join("l")).expect("link");
    assert!(check_inside_roots(&roots, s(&root.join("l")), "output path").is_err());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn dot_dot_after_a_missing_folder_is_refused() {
    let (base, root, roots) = layout("missing_dotdot");
    // On paper root/missing/../outdir/x.stl is root/outdir/x.stl; once a writer
    // creates root/missing it is outside/x.stl.
    symlink(base.join("outside"), root.join("outdir")).expect("link");
    let p = root.join("missing").join("..").join("outdir").join("x.stl");
    assert!(check_inside_roots(&roots, s(&p), "output path").is_err());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ordinary_paths_inside_the_root_still_pass() {
    let (base, root, roots) = layout("inside");
    std::fs::create_dir_all(root.join("sub")).expect("create sub");
    for p in [root.join("new.stl"), root.join("sub").join("..").join("x.stl"), root.join("new").join("deep.stl")] {
        assert!(check_inside_roots(&roots, s(&p), "output path").is_ok(), "{}", p.display());
    }
    let _ = std::fs::remove_dir_all(&base);
}
