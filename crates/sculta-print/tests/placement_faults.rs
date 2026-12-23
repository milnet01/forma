use sculta_core::import::import_mesh_bytes_with_opts;
use sculta_print::{
    default_material_for_printer, get_printer, load_sculta_script, mcp, DfmCheckStatus, DfmIssue,
    DfmOptions, DfmReport, PlacementMode,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Output};

fn audit(script: &str, printer_id: &str, placement: PlacementMode) -> DfmReport {
    let printer = get_printer(printer_id).expect("printer");
    let opts = DfmOptions { placement, ..Default::default() };
    load_sculta_script(&format!("units(\"mm\")\n{script}"), "part")
        .expect("eval script")
        .audit(printer, default_material_for_printer(printer), &opts)
}

fn issue<'a>(rep: &'a DfmReport, check: &str) -> &'a DfmIssue {
    rep.issues
        .iter()
        .find(|i| i.check == check)
        .unwrap_or_else(|| panic!("no {check} issue in {:?}", rep.issues))
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sculta-print"))
        .args(args)
        .output()
        .expect("run sculta-print")
}

/// Call one MCP tool and return its error flag and reply text.
fn call_mcp(tool: &str, arguments: Value) -> (bool, String) {
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments }
    });
    let result = mcp::handle_jsonrpc_value(&req).expect("MCP reply")["result"].take();
    let text = result["content"][0]["text"].as_str().expect("reply text").to_string();
    (result["isError"] == json!(true), text)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().expect("UTF-8 path").to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Export `script` with auto placement through the CLI and MCP; return each summary and file.
fn export_auto(dir: &TempDir, script: &str, ext: &str) -> [(Value, Vec<u8>); 2] {
    let src = dir.path("in.sculta");
    std::fs::write(&src, script).expect("write script");
    let cli_out = dir.path(&format!("cli.{ext}"));
    let out = run_cli(&["export", &src, "--out", &cli_out, "--placement", "auto", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let cli = serde_json::from_slice(&out.stdout).expect("CLI summary");
    let mcp_out = dir.path(&format!("mcp.{ext}"));
    let (is_err, text) = call_mcp(
        "print_export",
        json!({ "input": script, "out": &mcp_out, "placement": "auto" }),
    );
    assert!(!is_err, "{text}");
    let mcp = serde_json::from_str(&text).expect("MCP summary");
    [
        (cli, std::fs::read(cli_out).expect("CLI file")),
        (mcp, std::fs::read(mcp_out).expect("MCP file")),
    ]
}

fn assert_close(got: [f64; 3], want: [f64; 3], what: &str) {
    for k in 0..3 {
        assert!((got[k] - want[k]).abs() < 1e-3, "{what}: got {got:?}, want {want:?}");
    }
}

#[test]
fn fixed_placement_fails_a_part_above_the_bed() {
    let box_at = |z0: f64| format!("p = box(20, 20, 10, at=(100, 100, 0), z0={z0})");

    let floating = audit(&box_at(50.0), "bambu_p1s", PlacementMode::Fixed);
    assert!(!floating.printable);
    assert_eq!(floating.checks["bed_adhesion"], DfmCheckStatus::Fail);
    let iss = issue(&floating, "bed_adhesion");
    assert!((iss.measured_value.expect("height") - 50.0).abs() < 1e-9);
    assert!(iss.message.contains("floats 50.00 mm above the bed"), "{}", iss.message);

    for (z0, placement) in [
        (0.0, PlacementMode::Fixed),
        (0.02, PlacementMode::Fixed),
        (50.0, PlacementMode::Auto),
    ] {
        let rep = audit(&box_at(z0), "bambu_p1s", placement);
        assert!(rep.printable, "z0={z0} {placement:?}: {:?}", rep.issues);
        assert_eq!(rep.checks["bed_adhesion"], DfmCheckStatus::Pass);
    }

    // Resin parts are often raised to stand on supports.
    let resin = audit("p = box(20, 20, 10, at=(60, 40, 0), z0=5)", "formlabs_form_4", PlacementMode::Fixed);
    assert_eq!(resin.checks["bed_adhesion"], DfmCheckStatus::Warn, "{:?}", resin.issues);

    // SLS powder supports a part at any height.
    let sls = audit("p = box(20, 20, 10, at=(80, 80, 0), z0=50)", "formlabs_fuse_1p", PlacementMode::Fixed);
    assert_eq!(sls.checks["bed_adhesion"], DfmCheckStatus::Pass);
}

#[test]
fn a_misplaced_part_is_not_called_too_big() {
    let misplaced = audit("p = box(10, 10, 10, z0=0)", "bambu_p1s", PlacementMode::Fixed);
    assert_eq!(misplaced.checks["build_volume"], DfmCheckStatus::Fail);
    let iss = issue(&misplaced, "build_volume");
    assert!(iss.message.contains("position is outside the usable area by 5.000 mm"), "{}", iss.message);
    assert!(!iss.message.contains("dimensions"), "{}", iss.message);
    assert!((iss.measured_value.expect("overshoot") - 5.0).abs() < 1e-9);

    let too_big = audit("p = box(300, 10, 10, z0=0)", "bambu_p1s", PlacementMode::Fixed);
    let iss = issue(&too_big, "build_volume");
    assert!(iss.message.contains("part dimensions [300.00 x 10.00 x 10.00] mm exceed"), "{}", iss.message);
}

#[test]
fn auto_placement_moves_stl_obj_and_glb() {
    let dir = TempDir::new("placed_mesh");
    let one = "units(\"mm\")\na = box(50, 20, 10, at=(15, 0, 0), z0=30)";
    let two = "units(\"mm\")\na = box(20, 20, 10, z0=30)\nb = box(20, 20, 10, at=(30, 0, 0), z0=30)";
    let pins = "units(\"mm\")\n_pin = box(20, 20, 10, z0=30)\ninst(_pin, at=[(0,0,0),(30,0,0)], name=\"pin\")";
    // Each spans X -10..40, Y -10..10, Z 30..40, and the bed centre is (128, 128).
    let (want_min, want_max) = ([103.0, 118.0, 0.0], [153.0, 138.0, 10.0]);
    for script in [one, two, pins] {
        for (ext, to_mm) in [("stl", 1.0), ("obj", 1.0), ("glb", 1000.0)] {
            for (summary, bytes) in export_auto(&dir, script, ext) {
                let bb = import_mesh_bytes_with_opts(&bytes, ext, None).expect("reimport").aabb();
                assert_close((bb.min * to_mm).to_array(), want_min, ext);
                assert_close((bb.max * to_mm).to_array(), want_max, ext);
                for pose in [&summary["checked_pose"]["checked_bbox_min_mm"], &summary["bbox_min_mm"]] {
                    assert_eq!(pose, &json!(want_min), "{ext}");
                }
                for pose in [&summary["checked_pose"]["checked_bbox_max_mm"], &summary["bbox_max_mm"]] {
                    assert_eq!(pose, &json!(want_max), "{ext}");
                }
            }
        }
    }
}

#[test]
fn auto_placement_moves_step_points_and_cylinder_axis() {
    let dir = TempDir::new("placed_step");
    let script = "units(\"mm\")\np = cyl(5, 10, z0=30)";
    for (_, bytes) in export_auto(&dir, script, "step") {
        let step = String::from_utf8(bytes).expect("STEP text");
        assert_eq!(step.matches("=CYLINDRICAL_SURFACE(").count(), 1);
        // Half height on the axis: only the cylinder surface is placed there.
        assert!(step.contains("(128.00000000,128.00000000,5.00000000)"), "{step}");
        let mut points = 0;
        for line in step.lines().filter(|l| l.contains("=CARTESIAN_POINT(")) {
            let coords = line.rsplit('(').next().expect("coordinates");
            let p: Vec<f64> = coords
                .trim_end_matches([')', ';'])
                .split(',')
                .map(|c| c.parse().expect("number"))
                .collect();
            assert!((122.999..=133.001).contains(&p[0]), "{line}");
            assert!((122.999..=133.001).contains(&p[1]), "{line}");
            assert!((-0.001..=10.001).contains(&p[2]), "{line}");
            points += 1;
        }
        assert!(points > 0);
    }
}

#[test]
fn mcp_and_cli_share_the_nozzle_limits() {
    let dir = TempDir::new("nozzle");
    let script = "units(\"mm\")\np = box(20, 20, 10, z0=0)";
    let fit = json!({ "shaft_mm": 10.0, "clearance_mm": 0.15 });
    for (nozzle, ok) in [(0.04, false), (0.05, true), (5.0, true), (5.1, false), (1000.0, false)] {
        for (tool, args) in [
            ("print_check", json!({ "input": script, "nozzle": nozzle })),
            ("print_export", json!({ "input": script, "out": dir.path("n.stl"), "nozzle": nozzle })),
            ("print_profiles", json!({ "fit": &fit, "nozzle": nozzle })),
        ] {
            let (is_err, text) = call_mcp(tool, args);
            assert_eq!(is_err, !ok, "{tool} nozzle={nozzle}: {text}");
            assert!(ok || text.contains("must be in [0.05, 5] mm"), "{text}");
        }
        let out = run_cli(&["fit", "--shaft", "10", "--clearance", "0.15", "--nozzle", &nozzle.to_string()]);
        assert_eq!(out.status.code(), Some(if ok { 0 } else { 2 }), "CLI nozzle={nozzle}");
    }
}

#[test]
fn mcp_fit_refuses_a_bad_orientation_or_key() {
    let fit = |key: &str, value: Value| {
        let mut fit = json!({ "shaft_mm": 10.0, "clearance_mm": 0.15 });
        fit[key] = value;
        call_mcp("print_profiles", json!({ "fit": fit }))
    };
    for (key, value, want) in [
        ("orientation", json!(90), "'orientation' must be a string"),
        ("orientation", json!("sideways"), "invalid bore orientation 'sideways'"),
        ("orientaton", json!("horizontal"), "unknown key 'orientaton' in 'fit'"),
    ] {
        let (is_err, text) = fit(key, value);
        assert!(is_err && text.contains(want), "{text}");
    }
    let (is_err, text) = fit("orientation", json!("horizontal"));
    assert!(!is_err, "{text}");
    let body: Value = serde_json::from_str(&text).expect("fit JSON");
    assert_eq!(body["orientation"], "horizontal");

    let help = run_cli(&["--help"]);
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("[--orientation vertical|horizontal|angled (default: vertical)]"), "{help}");
}
