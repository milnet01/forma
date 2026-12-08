//! INV-6: with --root, every read and write must resolve inside a root, checked before
//! anything is written.

mod common;

use common::*;
use sculta_texture::pipeline::run;
use sculta_texture::roots::Roots;
use sculta_texture::texset::TextureSet;
use serde_json::json;
use std::path::PathBuf;

struct Layout {
    root: PathBuf,
    outside: PathBuf,
}

fn layout(name: &str) -> Layout {
    let base = scratch(name);
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).expect("root");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::copy(fixture("base.png"), root.join("in.png")).expect("copy");
    std::fs::copy(fixture("base.png"), outside.join("x.png")).expect("copy");
    std::os::unix::fs::symlink(outside.join("x.png"), root.join("link.png")).expect("symlink file");
    std::os::unix::fs::symlink(&outside, root.join("outdir")).expect("symlink dir");
    std::fs::write(
        outside.join("x.obj"),
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n",
    )
    .expect("obj");
    Layout { root, outside }
}

const SCRIPT: &str = r#"a = box(1,1,1) | mat("stone")"#;

fn confined(l: &Layout, image: &str, out: PathBuf) -> sculta_texture::pipeline::Request {
    let mut req = request(SCRIPT, json!({}), out);
    req.textures = TextureSet::from_value(
        &json!({ "materials": { "stone": { "base": image } } }),
        &l.root,
    )
    .expect("set");
    req.roots = Roots::new(std::slice::from_ref(&l.root));
    req
}

fn assert_refused(req: &sculta_texture::pipeline::Request, what: &str) {
    let err = run(req).expect_err(what);
    assert!(
        err.message.contains("outside the allowed --root"),
        "{what}: {}",
        err.message
    );
}

#[test]
fn inside_paths_work() {
    let l = layout("roots-ok");
    let req = confined(&l, "in.png", l.root.join("a.glb"));
    assert!(run(&req).is_ok());
}

#[test]
fn texture_paths_outside_are_refused() {
    let l = layout("roots-tex");
    let out = l.root.join("a.glb");
    assert_refused(
        &confined(&l, "../outside/x.png", out.clone()),
        "dot-dot texture",
    );
    assert_refused(
        &confined(
            &l,
            l.outside.join("x.png").to_str().expect("utf8"),
            out.clone(),
        ),
        "absolute texture",
    );
    assert_refused(&confined(&l, "link.png", out), "symlinked texture");
}

#[test]
fn output_paths_outside_are_refused() {
    let l = layout("roots-out");
    assert_refused(
        &confined(&l, "in.png", l.root.join("../outside/a.glb")),
        "dot-dot out",
    );
    assert_refused(
        &confined(&l, "in.png", l.outside.join("a.glb")),
        "absolute out",
    );
    assert_refused(
        &confined(&l, "in.png", l.root.join("outdir/a.glb")),
        "symlinked out",
    );
}

#[test]
fn dot_dot_after_a_missing_folder_is_refused() {
    let l = layout("roots-missing-dotdot");
    // "missing" does not exist, so ".." cannot be resolved on disk; the path really
    // lies under outdir, which points outside the root.
    let out = l.root.join("outdir/missing/../a.glb");
    assert_refused(
        &confined(&l, "in.png", out),
        "dot-dot after a missing folder",
    );
}

#[test]
fn a_dangling_symlink_out_of_the_root_is_refused() {
    let l = layout("roots-dangling");
    let target = l.outside.join("not-yet.glb");
    std::os::unix::fs::symlink(&target, l.root.join("dangle.glb")).expect("symlink");
    let req = confined(&l, "in.png", l.root.join("dangle.glb"));
    let result = run(&req).and_then(|o| sculta_texture::pipeline::write_outputs(&req, &o));
    assert!(
        !target.exists(),
        "the write followed the link out of the root"
    );
    let err = result.expect_err("a link pointing outside the root");
    assert!(
        err.message.contains("outside the allowed --root"),
        "{}",
        err.message
    );
}

#[test]
fn script_load_outside_is_refused() {
    let l = layout("roots-load");
    let mut req = confined(&l, "in.png", l.root.join("a.glb"));
    req.script = format!(
        "a = load(\"{}\") | mat(\"stone\")",
        l.outside.join("x.obj").display()
    );
    req.strict = false;
    let err = run(&req).expect_err("load outside the root");
    assert!(
        err.message.contains("outside the allowed --root"),
        "{}",
        err.message
    );
}

#[test]
fn a_mixed_request_writes_nothing() {
    let l = layout("roots-mixed");
    let good = l.root.join("a.glb");
    let mut req = confined(&l, "in.png", good.clone());
    req.render = Some(l.outside.join("p.png"));
    let err = sculta_texture::pipeline::run(&req)
        .and_then(|o| sculta_texture::pipeline::write_outputs(&req, &o))
        .expect_err("bad render path");
    assert!(
        err.message.contains("outside the allowed --root"),
        "{}",
        err.message
    );
    assert!(
        !good.exists(),
        "the good output was written before the bad one was refused"
    );
}
