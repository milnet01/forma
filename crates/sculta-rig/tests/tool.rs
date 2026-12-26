//! The `sculta-rig` command, on a post that bends in the middle.

#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A post 2 high from y = 0, bound to a lower and an upper bone (at y = 1), and a clip "bend" of one
/// second that tips the upper bone by `degrees`. A still node "Hat" stands beside it.
fn post(degrees: f32) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut add = |bytes: Vec<u8>| {
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push(serde_json::json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
        bin.extend(bytes);
    };
    let floats = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    // Three rings of four corners.
    let ring = [[-0.2, -0.2], [0.2, -0.2], [0.2, 0.2], [-0.2, 0.2]];
    let points: Vec<f32> =
        (0..3).flat_map(|y| ring.iter().flat_map(move |c| [c[0], y as f32, c[1]])).collect();
    let mut faces: Vec<u16> = vec![0, 1, 2, 0, 2, 3, 8, 10, 9, 8, 11, 10];
    for y in 0..2u16 {
        for k in 0..4u16 {
            let (a, b) = (y * 4 + k, y * 4 + (k + 1) % 4);
            faces.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    add(floats(&points));
    add(faces.iter().flat_map(|i| i.to_le_bytes()).collect());
    add((0..12).flat_map(|i| [u8::from(i >= 8), 0, 0, 0]).collect());
    add(floats(&[1.0, 0.0, 0.0, 0.0].repeat(12)));
    let moved = |y: f32| [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., y, 0., 1.];
    add(floats(&[moved(0.0), moved(-1.0)].concat()));
    add(floats(&[0.0, 1.0]));
    let half = degrees.to_radians() / 2.0;
    add(floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, half.sin(), half.cos()]));
    let accessor = |view: usize, kind: &str, component: u32, count: usize| serde_json::json!({"bufferView": view, "type": kind, "componentType": component, "count": count});
    let mut position = accessor(0, "VEC3", 5126, 12);
    position["min"] = serde_json::json!([-0.2, 0.0, -0.2]);
    position["max"] = serde_json::json!([0.2, 2.0, 0.2]);
    let json = serde_json::json!({
        "asset": {"version": "2.0"},
        "buffers": [{"byteLength": bin.len()}],
        "bufferViews": views,
        "accessors": [
            position, accessor(1, "SCALAR", 5123, faces.len()), accessor(2, "VEC4", 5121, 12),
            accessor(3, "VEC4", 5126, 12), accessor(4, "MAT4", 5126, 2), accessor(5, "SCALAR", 5126, 2),
            accessor(6, "VEC4", 5126, 2),
        ],
        "meshes": [
            {"primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 2, "WEIGHTS_0": 3}, "indices": 1}]},
            {"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]},
        ],
        "nodes": [
            {"name": "lower", "children": [1]}, {"name": "upper", "translation": [0, 1, 0]},
            {"name": "Post", "mesh": 0, "skin": 0},
            {"name": "Hat", "mesh": 1, "translation": [1, 0, 0]},
        ],
        "skins": [{"joints": [0, 1], "inverseBindMatrices": 4}],
        "scenes": [{"nodes": [0, 2, 3]}], "scene": 0,
        "animations": [{"name": "bend",
            "samplers": [{"input": 5, "output": 6}],
            "channels": [{"sampler": 0, "target": {"node": 1, "path": "rotation"}}]}],
    });
    glb(&serde_json::to_vec(&json).unwrap(), &bin)
}

fn glb(json: &[u8], bin: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, bytes, pad) in [(b"JSON", json, b' '), (b"BIN\0", bin, 0)] {
        let mut chunk = bytes.to_vec();
        chunk.resize(chunk.len().next_multiple_of(4), pad);
        body.extend((chunk.len() as u32).to_le_bytes());
        body.extend(kind);
        body.extend(chunk);
    }
    [b"glTF".as_slice(), &2u32.to_le_bytes(), &(body.len() as u32 + 12).to_le_bytes(), &body].concat()
}

fn folder(name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, bytes) in files {
        std::fs::write(dir.join(file), bytes).unwrap();
    }
    dir
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sculta-rig"))
        .args(args)
        .current_dir(dir)
        .env_remove("SCULTA_MCP_ROOT")
        .output()
        .unwrap()
}

/// What the command printed, after checking its exit code.
fn said(dir: &Path, args: &[&str], code: i32) -> String {
    let out = run(dir, args);
    let text = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {text}");
    text
}

/// Width, height and RGBA bytes.
fn picture(path: &Path) -> (usize, usize, Vec<u8>) {
    let file = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut bytes).unwrap();
    (info.width as usize, info.height as usize, bytes)
}

/// The left and right column holding any of the model, of frame `k` of `size` pixels.
fn columns(shot: &(usize, usize, Vec<u8>), k: usize, size: usize) -> (usize, usize) {
    let filled: Vec<usize> = (0..size)
        .filter(|x| (0..shot.1).any(|y| shot.2[(y * shot.0 + k * size + x) * 4 + 3] > 128))
        .collect();
    (filled[0], filled[filled.len() - 1])
}

#[test]
fn clips_are_listed_and_a_strip_shows_the_movement() {
    let dir = folder("rig_strip", &[("a.glb", post(90.0))]);
    assert!(said(&dir, &["clips", "a.glb"], 0).contains("bend: 1.000 s, 1 channels"));
    let strip = ["view", "a.glb", "--out", "s.png", "--clip", "bend", "--frames", "3", "--size", "64"];
    said(&dir, &[&strip[..], &["--from", "front", "--show", "Post"]].concat(), 0);
    let shot = picture(&dir.join("s.png"));
    assert_eq!((shot.0, shot.1), (192, 64));
    // Tipping about +Z moves the top to the left as seen from the front; the foot stays.
    let (first, last) = (columns(&shot, 0, 64), columns(&shot, 2, 64));
    assert!(last.0 + 15 < first.0, "{first:?} {last:?}");
    assert!(last.1.abs_diff(first.1) <= 1, "{first:?} {last:?}");
    // The file has no normals: the faces are lit all the same.
    let brightest = shot.2.chunks_exact(4).map(|p| p[0]).max().unwrap();
    assert!(brightest > 150, "{brightest}");
}

#[test]
fn one_moment_and_the_stored_pose_differ() {
    let dir = folder("rig_moment", &[("a.glb", post(90.0))]);
    let shot = |name: &str, more: &[&str]| {
        said(&dir, &[&["view", "a.glb", "--out", name, "--size", "64"], more].concat(), 0);
        picture(&dir.join(name)).2
    };
    let rest = shot("rest.png", &[]);
    assert_eq!(rest, shot("start.png", &["--clip", "bend", "--time", "0"]));
    assert_ne!(rest, shot("end.png", &["--clip", "bend", "--time", "1"]));
    assert_ne!(rest, shot("back.png", &["--from", "210"]));
}

#[test]
fn a_file_is_compared_by_mesh_and_by_clip() {
    let dir = folder("rig_diff", &[("a.glb", post(90.0)), ("b.glb", post(80.0))]);
    assert!(said(&dir, &["diff", "a.glb", "b.glb"], 0).contains("same"));
    assert!(said(&dir, &["diff", "a.glb", "a.glb", "--clips"], 0).contains("same"));
    assert!(said(&dir, &["diff", "a.glb", "b.glb", "--clips"], 1).contains("rotation"));
}

#[test]
fn check_counts_faults_and_says_which_grew() {
    let whole = post(0.0);
    let json = u32::from_le_bytes(whole[12..16].try_into().unwrap()) as usize;
    // Pull a top corner through the side of the post.
    let mut dented = whole.clone();
    let corner = 20 + json + 8 + 8 * 12;
    dented[corner..corner + 4].copy_from_slice(&5.0f32.to_le_bytes());
    dented[corner + 4..corner + 8].copy_from_slice(&0.5f32.to_le_bytes());
    let dir = folder("rig_check", &[("a.glb", whole), ("b.glb", dented)]);
    assert!(said(&dir, &["check", "a.glb"], 0).contains("Post"));
    said(&dir, &["check", "a.glb", "--against", "a.glb"], 0);
    assert!(said(&dir, &["check", "b.glb", "--against", "a.glb"], 1).contains("WORSE Post: intersect"));
}

#[test]
fn what_cannot_be_done_is_refused() {
    let good = post(90.0);
    let dir = folder("rig_refused", &[("a.glb", good.clone()), ("cut.glb", good[..good.len() / 2].to_vec()), ("m.png", good.clone())]);
    for (args, why) in [
        (&["view", "a.glb"][..], "--out"),
        (&["view", "a.glb", "--out", "p.jpg"], ".png"),
        (&["view", "a.glb", "--out", "p.png", "--time", "1"], "--clip"),
        (&["view", "a.glb", "--out", "p.png", "--clip", "walk"], "walk"),
        (&["view", "a.glb", "--out", "p.png", "--clip", "bend", "--time", "3"], "runs from"),
        (&["view", "a.glb", "--out", "p.png", "--clip", "bend", "--frames", "1"], "2 to 64"),
        (&["view", "a.glb", "--out", "p.png", "--size", "9999999"], "pixels"),
        (&["view", "a.glb", "--out", "p.png", "--show", "Shoe"], "Post, Hat"),
        (&["view", "a.glb", "--out", "p.png", "--from", "nan"], "--from"),
        (&["view", "a.glb", "--out", "p.png", "--wide"], "--wide"),
        (&["clips", "cut.glb"], "cut.glb"),
        (&["clips", "gone.glb"], "gone.glb"),
        (&["diff", "a.glb"], "2 .glb"),
        (&["bake"], "bake"),
        (&["view", "m.png", "--out", "./m.png"], "would replace"),
    ] {
        let text = said(&dir, args, 2);
        assert!(text.contains(why), "{args:?}: {text}");
    }
    assert!(!dir.join("p.png").exists());
}

/// Every single wrong byte in the file's description, and every shorter file: an answer or an error.
#[test]
fn a_damaged_file_never_crashes_the_reader() {
    let good = post(90.0);
    let json = u32::from_le_bytes(good[12..16].try_into().unwrap()) as usize;
    let try_it = |bytes: &[u8]| {
        let Ok(g) = sculta_rig::glb::parse(bytes) else { return };
        let Ok(rig) = sculta_rig::rig::Rig::new(&g) else { return };
        let _ = sculta_rig::check::check(&rig, None);
        let moment = sculta_rig::Moment::At("bend", 0.5);
        let _ = sculta_rig::view(&g, &sculta_rig::View { moment, show: &[], yaw: 0.0, pitch: 0.0, size: 8 });
        let _ = sculta_rig::diff::compare_meshes(&g, &g);
        let _ = sculta_rig::diff::compare_clips(&g, &g);
    };
    for at in 20..20 + json {
        if good[at].is_ascii_digit() {
            for digit in *b"09-" {
                let mut bad = good.clone();
                bad[at] = digit;
                try_it(&bad);
            }
        }
    }
    for len in (0..good.len()).step_by(7) {
        try_it(&good[..len]);
    }
}

#[test]
fn root_limits_every_read_and_write() {
    let dir = folder("rig_root", &[("a.glb", post(90.0))]);
    std::fs::create_dir(dir.join("in")).unwrap();
    std::fs::write(dir.join("in/a.glb"), post(90.0)).unwrap();
    for args in [
        &["clips", "a.glb"][..],
        &["view", "in/a.glb", "--out", "p.png"],
        &["diff", "in/a.glb", "in/../a.glb"],
        &["check", "in/a.glb", "--against", "a.glb"],
    ] {
        assert!(said(&dir, &[&["--root", "in"], args].concat(), 2).contains("outside the allowed"));
    }
    said(&dir, &["view", "in/a.glb", "--out", "in/p.png", "--root", "in"], 0);
    assert!(dir.join("in/p.png").exists() && !dir.join("p.png").exists());
}

/// The parts of a file made by `post`, for a test to change.
fn open(file: &[u8]) -> (serde_json::Value, Vec<u8>) {
    let json = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    (serde_json::from_slice(&file[20..20 + json]).unwrap(), file[28 + json..].to_vec())
}

#[test]
fn every_kind_of_change_to_a_mesh_is_reported() {
    let (json, bin) = open(&post(90.0));
    let changed = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut json = json.clone();
        edit(&mut json);
        glb(&serde_json::to_vec(&json).unwrap(), &bin)
    };
    let dir = folder("rig_changes", &[("a.glb", post(90.0))]);
    type Edit<'a> = &'a dyn Fn(&mut serde_json::Value);
    let cases: [(Edit, &str); 6] = [
        (&|j| j["accessors"][1]["count"] = 57.into(), "20 and 19 faces"),
        (&|j| j["accessors"][1]["byteOffset"] = 0.into(), "same"),
        (&|j| j["nodes"][3]["translation"][0] = 2.into(), "mesh Hat: placed differently"),
        (&|j| j["nodes"][3]["name"] = "Cap".into(), "mesh Cap: only in the second"),
        (&|j| j["meshes"][1]["primitives"][0]["material"] = 0.into(), "another material"),
        (
            &|j| {
                let hat = j["nodes"][3].clone();
                j["nodes"].as_array_mut().unwrap().push(hat);
            },
            "mesh Hat (2): only in the second",
        ),
    ];
    for (edit, why) in cases {
        std::fs::write(dir.join("b.glb"), changed(edit)).unwrap();
        let text = said(&dir, &["diff", "a.glb", "b.glb"], i32::from(why != "same"));
        assert!(text.contains(why), "{why}: {text}");
    }
    // Two corners of one face swapped: the same points, turned inside out.
    let mut turned = bin.clone();
    turned.swap(144, 146);
    std::fs::write(dir.join("b.glb"), glb(&serde_json::to_vec(&json).unwrap(), &turned)).unwrap();
    assert!(said(&dir, &["diff", "a.glb", "b.glb"], 1).contains("1 faces join other points"));
}

/// Small files that ask for a great deal of work.
#[test]
fn a_small_file_cannot_ask_for_endless_work() {
    let (json, bin) = open(&post(90.0));
    let made = |edit: &dyn Fn(&mut serde_json::Value), bin: &[u8]| {
        let mut json = json.clone();
        edit(&mut json);
        json["buffers"][0]["byteLength"] = bin.len().into();
        glb(&serde_json::to_vec(&json).unwrap(), bin)
    };
    let repeated = made(
        &|j| {
            let zeros = serde_json::json!({"type": "VEC3", "componentType": 5126, "count": 3_300_000});
            j["accessors"].as_array_mut().unwrap().push(zeros);
            j["meshes"][1] = serde_json::json!({"primitives": [{"attributes": {"POSITION": 7}}]});
            let hat = j["nodes"][3].clone();
            j["nodes"].as_array_mut().unwrap().extend(vec![hat; 200]);
        },
        &bin,
    );
    // Many layers of one large face.
    let mut layers = bin.clone();
    let faces: Vec<u8> = [0u16, 4, 1].repeat(400_000).iter().flat_map(|i| i.to_le_bytes()).collect();
    layers.extend(&faces);
    let layered = made(
        &|j| {
            j["bufferViews"][1] =
                serde_json::json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": faces.len()});
            j["accessors"][1]["count"] = 1_200_000.into();
            j["materials"] = serde_json::json!([{"alphaMode": "BLEND", "doubleSided": true}]);
            j["meshes"][1]["primitives"][0]["material"] = 0.into();
        },
        &layers,
    );
    let dir = folder("rig_endless", &[("many.glb", repeated), ("layers.glb", layered)]);
    let start = std::time::Instant::now();
    assert!(said(&dir, &["check", "many.glb"], 2).contains("too often"));
    assert!(said(&dir, &["view", "many.glb", "--out", "p.png"], 2).contains("too often"));
    let view = ["view", "layers.glb", "--out", "p.png", "--show", "Hat", "--size", "2000"];
    assert!(said(&dir, &view, 2).contains("behind each other"));
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}
