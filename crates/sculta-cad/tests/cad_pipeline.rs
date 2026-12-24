//! End-to-end integration tests for `sculta-cad`:
//! 1. Sculta -> analytic STEP AP214 -> `sculta-cad` STEP inspect & import roundtrip (units, assembly, colors, analytic tags)
//! 2. NURBS Coons & rational surface evaluation + tessellation
//! 3. Subtractive CNC DFM audit (machinable flange vs deep narrow bore + sharp corners)
//! 4. ISO 286 clearance/transition/interference fits + ISO metric fastener hardware table
//! 5. Parametric slider schema extraction, bounded overrides, drift diffs & re-evaluation
//! 6. Spatial grounding: point-at-the-part analytic surface probe + Named Spots rebuild survival
//! 7. JSON-RPC 2.0 MCP server tool dispatch

use sculta_cad::{
    apply_param_overrides, audit_cnc_scene, compute_iso_fit, eval_with_params, extract_params,
    import_step_bytes, inspect_step_bytes, list_metric_fasteners, lookup_metric_fastener, mcp,
    probe_scene_surface, verify_anchors, AnchorStatus, CncCheckStatus, CncMachine, CncMaterial,
    CncOptions, FitClass, NamedAnchor, NurbsSurface, NurbsTessOptions, ProbedSurfaceKind,
};
use sculta_core::math::Vec3;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn step_analytic_export_and_import_roundtrip_preserves_colors_and_assembly() {
    let script = r#"
units("mm")
base = box(40, 30, 10)
  | cut(cyl(5, 20, segs=32))
  | mat("steel", color=(0.55, 0.65, 0.78))
pin = cyl(4.5, 18, segs=32)
  | move(0, 0, 4)
  | mat("brass", color=(0.85, 0.72, 0.30))
"#;
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, script).expect("eval script");

    let step_bytes = scene.export_scene_bytes("step").expect("export STEP");
    let summary = inspect_step_bytes(&step_bytes).expect("inspect STEP");
    assert_eq!(summary.unit, "mm");
    assert_eq!(summary.solids.len(), 2);
    assert!(
        !summary.assembly.is_empty(),
        "multi-part STEP should contain assembly links"
    );
    assert!(
        summary.total_surfaces.get("Plane").copied().unwrap_or(0) >= 6,
        "expected analytic Plane faces in STEP, got {:?}",
        summary.total_surfaces
    );
    assert!(
        summary.total_surfaces.get("Cylinder").copied().unwrap_or(0) >= 2,
        "expected analytic Cylinder faces in STEP, got {:?}",
        summary.total_surfaces
    );
    assert!(
        summary.colors.len() >= 2,
        "expected AP214 COLOUR_RGB materials in STEP"
    );

    let imported = import_step_bytes(&step_bytes).expect("import STEP");
    assert_eq!(imported.scene.part_names().len(), 2);
    for name in imported.scene.part_names() {
        let mesh = imported.scene.get_part(&name).expect("part mesh");
        assert!(mesh.faces.len() >= 6, "imported part '{name}' has faces");
        assert!(
            !mesh.surfaces.is_empty(),
            "imported part '{name}' should preserve AnalyticSurface table"
        );
    }
}

#[test]
fn nurbs_coons_patch_evaluates_and_tessellates() {
    let patch = NurbsSurface::coons_patch(
        &[
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(5.0, 0.0, 2.0),
            Vec3::new(10.0, 0.0, 0.0),
        ],
        &[
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(5.0, 10.0, 2.0),
            Vec3::new(10.0, 10.0, 0.0),
        ],
        &[
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 5.0, 1.0),
            Vec3::new(0.0, 10.0, 0.0),
        ],
        &[
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 5.0, 1.0),
            Vec3::new(10.0, 10.0, 0.0),
        ],
    )
    .expect("build Coons NURBS patch");

    let (mid, n) = patch.eval_point_and_normal(0.5, 0.5);
    assert!((mid.x - 5.0).abs() < 1e-6);
    assert!((mid.y - 5.0).abs() < 1e-6);
    assert!(
        mid.z > 1.0,
        "dome midpoint should arch upward, got {}",
        mid.z
    );
    assert!(n.z.abs() > 0.9, "midpoint normal should point near ±Z");

    let mesh = patch
        .tessellate(NurbsTessOptions {
            u_segs: 8,
            v_segs: 8,
            ..Default::default()
        })
        .expect("tessellate NURBS patch");
    assert_eq!(mesh.verts.len(), 81);
    assert!(mesh.faces.len() == 64 || mesh.faces.len() == 128);
}

#[test]
fn cnc_dfm_audits_bore_aspect_ratio_and_clean_flange() {
    let clean_script = r#"
units("mm")
plate = box(60, 40, 10) | cut(cyl(5.0, 20, segs=32))
"#;
    let mut clean_scene = Scene::new();
    eval_script(&mut clean_scene, Dialect::Pipe, clean_script).expect("eval clean plate");
    let clean_reports = audit_cnc_scene(
        &clean_scene,
        CncOptions {
            machine: CncMachine::ThreeAxis,
            material: CncMaterial::Alu6061,
            min_endmill_radius_mm: 1.0,
            scale_to_mm: 1.0,
        },
    )
    .expect("audit clean");
    assert_eq!(clean_reports.len(), 1);
    assert_ne!(
        clean_reports[0].overall,
        CncCheckStatus::Fail,
        "clean 10 mm flange with O10 bore should pass"
    );

    let deep_bore_script = r#"
units("mm")
block = box(30, 30, 40) | cut(cyl(1.5, 50, segs=32))
"#;
    let mut deep_scene = Scene::new();
    eval_script(&mut deep_scene, Dialect::Pipe, deep_bore_script).expect("eval deep bore");
    let deep_reports = audit_cnc_scene(&deep_scene, CncOptions::default()).expect("audit deep");
    let bore_check = deep_reports[0]
        .checks
        .iter()
        .find(|c| c.id == "bore_depth_ratio")
        .expect("bore_depth_ratio check");
    assert_eq!(
        bore_check.status,
        CncCheckStatus::Fail,
        "40 mm deep O3 mm bore (L/D=13.3x) must fail bore_depth_ratio"
    );
    assert_eq!(deep_reports[0].overall, CncCheckStatus::Fail);
}

#[test]
fn iso_286_fits_and_metric_fasteners() {
    let clearance = compute_iso_fit(20.0, "H7", "g6").expect("H7/g6");
    assert_eq!(clearance.fit_class, FitClass::Clearance);
    assert!(clearance.min_clearance_um > 0.0);

    let transition = compute_iso_fit(20.0, "H7", "k6").expect("H7/k6");
    assert_eq!(transition.fit_class, FitClass::Transition);

    let interference = compute_iso_fit(20.0, "H7", "p6").expect("H7/p6");
    assert_eq!(interference.fit_class, FitClass::Interference);
    assert!(interference.max_clearance_um < 0.0);

    // ISO 286-1:2010 §4.3.2.5 example 1: 20 K7 = -15..+6 um, 20 h6 = -13..0 um.
    let k7_h6 = compute_iso_fit(20.0, "K7", "h6").expect("20 K7/h6");
    assert_eq!(k7_h6.hole.lower_um, -15.0);
    assert_eq!(k7_h6.hole.upper_um, 6.0);
    assert_eq!(k7_h6.shaft.lower_um, -13.0);
    assert_eq!(k7_h6.shaft.upper_um, 0.0);
    assert_eq!(k7_h6.min_clearance_um, -15.0);
    assert_eq!(k7_h6.max_clearance_um, 19.0);
    assert_eq!(k7_h6.fit_class, FitClass::Transition);

    // DIN ISO 286-2 tabulated IT7 at boundary: 10 H7 = 0..+15 um (>6..=10), 10.01 H7 = 0..+18 um.
    let h7_10 = compute_iso_fit(10.0, "H7", "g6").expect("10 H7/g6");
    assert_eq!(h7_10.hole.lower_um, 0.0);
    assert_eq!(h7_10.hole.upper_um, 15.0);
    let h7_10_plus = compute_iso_fit(10.01, "H7", "g6").expect("10.01 H7/g6");
    assert_eq!(h7_10_plus.hole.upper_um, 18.0);

    // Boundary check for K7 at <=3 mm (ES = 0) vs >3..=6 mm (ES = +3, EI = -9) and K9 (ES = 0).
    let k7_3 = compute_iso_fit(3.0, "K7", "h6").expect("3 K7/h6");
    assert_eq!((k7_3.hole.lower_um, k7_3.hole.upper_um), (-10.0, 0.0));
    let k7_5 = compute_iso_fit(5.0, "K7", "h6").expect("5 K7/h6");
    assert_eq!((k7_5.hole.lower_um, k7_5.hole.upper_um), (-9.0, 3.0));
    let k9_20 = compute_iso_fit(20.0, "K9", "h6").expect("20 K9/h6");
    assert_eq!((k9_20.hole.lower_um, k9_20.hole.upper_um), (-52.0, 0.0));

    let m3 = lookup_metric_fastener("m3").expect("M3 spec");
    assert!((m3.tap_drill_mm - 2.5).abs() < 1e-6);
    assert!((m3.clearance_normal_mm - 3.4).abs() < 1e-6);
    assert!(list_metric_fasteners().len() >= 9);
}

#[test]
fn parametric_schema_extraction_bounds_and_override_eval() {
    let script = r#"
units("mm")
width = 50.0    # [20..120, step=1] mm: Outer flange width
bore_r = 6.0    # [2..20, step=0.5] mm: Center bore radius
thick = 8.0     # [4..25] mm: Plate thickness

flange = box(width, 30, thick) | cut(cyl(bore_r, thick * 2, segs=32))
"#;
    let schema = extract_params(script);
    assert_eq!(schema.params.len(), 3);
    assert_eq!(schema.params[0].name, "width");
    assert_eq!(schema.params[0].min, Some(20.0));
    assert_eq!(schema.params[0].max, Some(120.0));
    assert_eq!(schema.params[0].step, Some(1.0));
    assert_eq!(schema.params[0].unit.as_deref(), Some("mm"));

    // Out-of-bounds override must be rejected when enforce_bounds=true.
    let mut bad = BTreeMap::new();
    bad.insert("width".to_string(), 250.0);
    assert!(apply_param_overrides(script, &bad, true).is_err());

    // Valid override updates geometry dimensions accurately.
    let mut good = BTreeMap::new();
    good.insert("width".to_string(), 80.0);
    good.insert("bore_r".to_string(), 10.0);
    let res = eval_with_params(script, &good, true, true).expect("eval overrides");
    assert!(res.schema.params[0].drifted);
    let mesh = res.scene.get_part("flange").expect("flange part");
    let inv = sculta_core::MeshInvariants::compute(mesh);
    let dx = inv.bbox_max[0] - inv.bbox_min[0];
    assert!((dx - 80.0).abs() < 1e-3, "expected width 80.0, got {dx}");
}

#[test]
fn spatial_surface_probe_and_named_anchor_verification() {
    let v1_script = r#"
units("mm")
plate = box(40, 40, 10) | cut(cyl(8.0, 20, segs=32))
"#;
    let mut scene_v1 = Scene::new();
    eval_script(&mut scene_v1, Dialect::Pipe, v1_script).expect("eval v1");

    // Probe a point right next to the inner cylindrical bore wall at (+8, 0, 0).
    let bore_hit = probe_scene_surface(&scene_v1, [7.9, 0.0, 0.0], None).expect("probe bore");
    match bore_hit.surface {
        ProbedSurfaceKind::Cylinder {
            diameter,
            concave_bore,
            ..
        } => {
            assert!(
                (diameter - 16.0).abs() < 1e-2,
                "expected O16 bore, got {diameter}"
            );
            assert!(
                concave_bore,
                "inner hole should be classified as concave_bore"
            );
        }
        other => panic!("expected Cylinder bore surface, got {other:?}"),
    }

    // Attach Named Spots on the top face (z=5) and bore wall (x=8, z=0), then rebuild thicker.
    let anchors = vec![
        NamedAnchor {
            name: "top_datum".into(),
            part: Some("plate".into()),
            point: [15.0, 0.0, 5.0],
            expected_normal: Some([0.0, 0.0, 1.0]),
        },
        NamedAnchor {
            name: "bore_wall".into(),
            part: Some("plate".into()),
            point: [8.0, 0.0, 0.0],
            expected_normal: None,
        },
    ];
    let v1_checks = verify_anchors(&scene_v1, &anchors, 0.25, 4.0, 10.0);
    assert_eq!(v1_checks[0].status, AnchorStatus::OnSurface);
    assert_eq!(v1_checks[1].status, AnchorStatus::OnSurface);

    // Rebuild with narrower plate (x spans -10..+10) and larger bore (r=9):
    // top_datum at x=15 is now 5 mm outside the plate (Detached); bore_wall moved 1 mm (Drifted)!
    let v2_script = r#"
units("mm")
plate = box(20, 40, 10) | cut(cyl(9.0, 20, segs=32))
"#;
    let mut scene_v2 = Scene::new();
    eval_script(&mut scene_v2, Dialect::Pipe, v2_script).expect("eval v2");
    let v2_checks = verify_anchors(&scene_v2, &anchors, 0.25, 4.5, 10.0);
    assert_eq!(v2_checks[0].status, AnchorStatus::Detached);
    assert_eq!(v2_checks[1].status, AnchorStatus::Drifted);
}

#[test]
fn mcp_jsonrpc_lists_tools_and_executes_cad_calls() {
    let list_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list"
    });
    let list_resp = mcp::handle_request(&list_req).expect("tools/list response");
    let tools = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(tools.len(), 8);

    let fit_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "cad_iso_fit",
            "arguments": { "nominal_mm": 12.0, "hole": "H7", "shaft": "g6" }
        }
    });
    let fit_resp = mcp::handle_request(&fit_req).expect("cad_iso_fit response");
    assert_eq!(fit_resp["result"]["isError"], json!(false));
    let txt = fit_resp["result"]["content"][0]["text"]
        .as_str()
        .expect("text content");
    assert!(txt.contains("H7/g6"));
    assert!(txt.contains("clearance"));
}

#[test]
fn cli_binary_fit_and_hardware_json_succeed() {
    let bin = env!("CARGO_BIN_EXE_sculta-cad");

    let fit_out = std::process::Command::new(bin)
        .args(["fit", "20", "H7", "g6", "--json"])
        .output()
        .expect("run sculta-cad fit");
    assert!(fit_out.status.success());
    let fit_json: serde_json::Value =
        serde_json::from_slice(&fit_out.stdout).expect("valid fit JSON");
    assert_eq!(fit_json["fit_class"], "clearance");

    let hw_out = std::process::Command::new(bin)
        .args(["hardware", "M4", "--json"])
        .output()
        .expect("run sculta-cad hardware");
    assert!(hw_out.status.success());
    let hw_json: serde_json::Value =
        serde_json::from_slice(&hw_out.stdout).expect("valid hardware JSON");
    assert_eq!(hw_json["size"], "M4");
    assert_eq!(hw_json["tap_drill_mm"], 3.3);
}

#[test]
fn step_import_skips_a_bspline_face_with_hostile_counts() {
    // #682: knot multiplicities and the degree come from the file. Values that do not fit the
    // control net are refused before they size anything, and the face is reported as skipped.
    // The counts are moderate (10 million) so a regression costs memory, not the machine.
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "units(\"mm\")\nb = box(20, 30, 40)").expect("eval script");
    let good = String::from_utf8(scene.export_scene_bytes("step").expect("export STEP")).unwrap();
    let at = good.find("=PLANE(").expect("PLANE entity");
    let end = at + good[at..].find(';').expect("statement end");
    for surface in [
        "=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#999990,#999991),(#999992,#999993)),.UNSPECIFIED.,.F.,.F.,.F.,(10000000,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
        "=B_SPLINE_SURFACE_WITH_KNOTS('',10000000,1,((#999990,#999991),(#999992,#999993)),.UNSPECIFIED.,.F.,.F.,.F.,(10000001,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
    ] {
        let points = "#999990=CARTESIAN_POINT('',(0.,0.,0.));\n#999991=CARTESIAN_POINT('',(0.,1.,0.));\n#999992=CARTESIAN_POINT('',(1.,0.,0.));\n#999993=CARTESIAN_POINT('',(1.,1.,0.));\nENDSEC;\nEND-ISO-10303-21;";
        let bad = format!("{}{surface}{}", &good[..at], &good[end..]).replace("ENDSEC;\nEND-ISO-10303-21;", points);
        let lossy = import_step_bytes(bad.as_bytes()).expect("import STEP");
        assert!(!lossy.is_watertight());
        let note = lossy.defect_summary().expect("defect summary");
        assert!(note.contains("BSplineSurface=1"), "{note}");
    }
}

#[test]
fn step_import_reports_skipped_faces_and_open_solids() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        "units(\"mm\")\nb = box(20, 30, 40)",
    )
    .expect("eval script");
    let good = String::from_utf8(scene.export_scene_bytes("step").expect("export STEP")).unwrap();

    let clean = import_step_bytes(good.as_bytes()).expect("import STEP");
    assert!(clean.is_watertight(), "{:?}", clean.defect_summary());
    assert!(clean.skipped_faces.is_empty() && clean.open_parts.is_empty());

    // Swap one PLANE for a surface kind the importer cannot tessellate.
    let at = good.find("=PLANE(").expect("PLANE entity");
    let end = at + good[at..].find(';').expect("statement end");
    let bad = format!(
        "{}=SURFACE_OF_LINEAR_EXTRUSION('',#999998,#999999){}",
        &good[..at],
        &good[end..]
    );
    let lossy = import_step_bytes(bad.as_bytes()).expect("import STEP");
    assert!(!lossy.is_watertight());
    assert_eq!(
        lossy.skipped_faces,
        BTreeMap::from([("SURFACE_OF_LINEAR_EXTRUSION".to_string(), 1)])
    );
    assert_eq!(lossy.open_parts, lossy.scene.part_names());
    let note = lossy.defect_summary().expect("defect summary");
    assert!(note.contains("SURFACE_OF_LINEAR_EXTRUSION=1"), "{note}");

    // A second solid with a missing shell must not silently disappear from an assembly.
    let missing = good.replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#999997=MANIFOLD_SOLID_BREP('lost',#999998);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let partial = import_step_bytes(missing.as_bytes()).unwrap();
    assert_eq!(partial.open_parts, ["lost"]);
    assert!(!partial.is_watertight());

    // MCP reports the same defects.
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "cad_import_step", "arguments": { "input": bad } } });
    let resp = mcp::handle_request(&req).expect("cad_import_step response");
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    let body: serde_json::Value = serde_json::from_str(text).expect("JSON result");
    assert_eq!(body["watertight"], json!(false), "{text}");
    assert_eq!(body["skipped_faces"]["SURFACE_OF_LINEAR_EXTRUSION"], 1);
    assert_eq!(body["open_parts"].as_array().map(Vec::len), Some(1));

    // CLI: strict by default (exit 3, nothing written); --no-strict warns and exports.
    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cad_step_skipped_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("good.step"), &good).unwrap();
    std::fs::write(base.join("bad.step"), &bad).unwrap();
    let run = |step: &str, out: &str, extra: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
            .arg("import-step")
            .arg(base.join(step))
            .arg("--out")
            .arg(base.join(out))
            .arg("--json")
            .args(extra)
            .output()
            .expect("run sculta-cad import-step")
    };

    let ok = run("good.step", "good.glb", &[]);
    assert_eq!(ok.status.code(), Some(0));
    assert!(base.join("good.glb").is_file());

    let strict = run("bad.step", "strict.glb", &[]);
    assert_eq!(strict.status.code(), Some(3));
    assert!(!base.join("strict.glb").exists());
    let stderr = String::from_utf8_lossy(&strict.stderr);
    assert!(stderr.contains("SURFACE_OF_LINEAR_EXTRUSION=1"), "{stderr}");
    let payload: serde_json::Value = serde_json::from_slice(&strict.stdout).expect("valid JSON");
    assert_eq!(payload["watertight"], json!(false));
    assert_eq!(payload["skipped_faces"]["SURFACE_OF_LINEAR_EXTRUSION"], 1);
    assert!(payload["exported"].is_null());

    let loose = run("bad.step", "loose.glb", &["--no-strict"]);
    assert_eq!(loose.status.code(), Some(0));
    assert!(base.join("loose.glb").is_file());
    assert!(String::from_utf8_lossy(&loose.stderr).contains("warning: incomplete STEP import"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn mcp_root_limits_reads_writes_and_load() {
    use std::path::PathBuf;
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cad_mcp_root_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let tet = "v 0 0 0\nv 10 0 0\nv 0 10 0\nv 0 0 10\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
    std::fs::write(root.join("tet.obj"), tet).unwrap();
    std::fs::write(outside.join("tet.obj"), tet).unwrap();
    std::fs::write(outside.join("part.sculta"), "p = box(10, 10, 10)\n").unwrap();
    std::fs::write(
        outside.join("part.step"),
        "ISO-10303-21;\nEND-ISO-10303-21;\n",
    )
    .unwrap();
    let p = |d: &PathBuf, f: &str| d.join(f).to_str().unwrap().to_string();
    let roots = vec![std::fs::canonicalize(&root).unwrap()];
    let call = |name: &str, args: serde_json::Value| -> (bool, String) {
        let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let resp = mcp::handle_request_with_roots(&req, &roots).expect("response");
        (
            resp["result"]["isError"].as_bool().unwrap(),
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string(),
        )
    };
    let script = "p = box(10, 10, 10)";
    let refused = [
        call(
            "cad_params",
            json!({ "input": script, "out": p(&outside, "a.glb") }),
        ),
        call(
            "cad_params",
            json!({ "input": script, "out": p(&root, "../outside/b.glb") }),
        ),
        call(
            "cad_params",
            json!({ "input": p(&outside, "part.sculta"), "out": p(&root, "c.glb") }),
        ),
        call(
            "cad_import_step",
            json!({ "input": p(&outside, "part.step"), "out": p(&root, "d.glb") }),
        ),
        call(
            "cad_import_step",
            json!({ "input": "ISO-10303-21;\nEND-ISO-10303-21;", "out": p(&outside, "e.glb") }),
        ),
        call(
            "cad_inspect_step",
            json!({ "input": p(&outside, "part.step") }),
        ),
        call("cad_cnc_check", json!({ "input": p(&outside, "tet.obj") })),
        call(
            "cad_probe",
            json!({ "input": format!("p = load(\"{}\")", p(&outside, "tet.obj")), "point": [1, 1, 0] }),
        ),
        call(
            "cad_params",
            json!({ "input": format!("p = load(\"{}\")", p(&outside, "tet.obj")), "out": p(&root, "f.glb") }),
        ),
    ];
    for (i, (is_err, text)) in refused.iter().enumerate() {
        assert!(*is_err, "call {} should be refused: {text}", i + 1);
        assert!(
            text.contains("outside the allowed --root"),
            "call {}: {text}",
            i + 1
        );
    }
    let mut outside_files: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    outside_files.sort();
    assert_eq!(
        outside_files,
        ["part.sculta", "part.step", "tet.obj"],
        "nothing may be written outside the root"
    );
    assert!(
        std::fs::read_dir(&root).unwrap().count() == 1,
        "refused calls must write nothing"
    );

    // Everything inside the root still works, load() included.
    let (is_err, text) = call(
        "cad_params",
        json!({ "input": format!("p = load(\"{}\")", p(&root, "tet.obj")), "out": p(&root, "g.glb") }),
    );
    assert!(!is_err, "{text}");
    assert!(root.join("g.glb").is_file());
    let (is_err, text) = call("cad_cnc_check", json!({ "input": p(&root, "tet.obj") }));
    assert!(!is_err, "{text}");

    // Without a root the server keeps its unrestricted behaviour.
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "cad_params", "arguments": { "input": script, "out": p(&outside, "h.glb") } } });
    let resp = mcp::handle_request(&req).unwrap();
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    assert!(
        !resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains('\n'),
        "sculta-cad MCP response must be compact single-line JSON"
    );
    assert!(outside.join("h.glb").is_file());

    // A mistyped flag must fail instead of starting an unrestricted server.
    let typo = std::process::Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .args(["--mcp", "--roots", root.to_str().unwrap()])
        .env_remove("SCULTA_MCP_ROOT")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(typo.status.code(), Some(2));

    // Nor may a --log with its path left out take the next option as the path.
    let no_path = std::process::Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .args(["--mcp", "--log", &format!("--root={}", root.to_str().unwrap())])
        .env_remove("SCULTA_MCP_ROOT")
        .current_dir(&base)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(no_path.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&no_path.stderr).contains("--log requires a file path"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn curved_step_roundtrips_preserve_topology_and_volume() {
    for shape in [
        "torus(10, 3)",
        "torus(18, 5) | rot(11, 31, 21) | move(4, -1, 20)",
        "sphere(15) | cut(cyl(5, 40))",
        // The sphere center lies outside this bore. A short arc can
        // give a closed mesh with less than a fifth of the right volume.
        "sphere(15) | cut(cyl(5, 40), at=(7, 0, 0))",
        "box(30, 20, 8) | cut(cyl(4, 20)) | rot(15, 25, 0)",
        "cone(6, 3, 10) | rot(15, 25, 0)",
        "cone(6, 0, 10) | rot(15, 25, 0)",
        "pipe(6, 4, 10) | rot(15, 25, 0)",
    ] {
        let mut src = Scene::new();
        src.strict_manifold = true;
        let script = format!("units(\"mm\")\np = {shape}");
        eval_script(&mut src, Dialect::Pipe, &script).unwrap();
        let before = src.get_invariants("p").unwrap();
        let step = src.export_scene_bytes("step").unwrap();
        let imported = import_step_bytes(&step).unwrap();
        assert!(
            imported.is_watertight(),
            "{shape}: {:?}",
            imported.defect_summary()
        );
        let after = imported.scene.get_invariants("p").unwrap();
        assert_eq!(after.components, before.components, "{shape}");
        assert_eq!(after.genus, before.genus, "{shape}");
        let mesh = imported.scene.get_part("p").unwrap();
        assert!(
            !sculta_core::boolean::has_self_intersections(mesh),
            "{shape}"
        );
        let drift = (after.volume / before.volume - 1.0).abs();
        assert!(drift < 0.02, "{shape}: volume drift {drift}");
    }
}

#[test]
fn cad_convert_step_to_usda_3mf_and_2d_dxf_section() {
    let mut src = Scene::new();
    src.strict_manifold = true;
    eval_script(
        &mut src,
        Dialect::Pipe,
        "units(\"mm\")\nflange = box(40, 30, 8) | cut(cyl(5, 20))",
    )
    .unwrap();
    let before = src.get_invariants("flange").unwrap();
    let step_bytes = src.export_scene_bytes("step").unwrap();

    let dir = std::env::temp_dir().join(format!("sculta_cad_convert_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let step_path = dir.join("flange.step");
    let usda_path = dir.join("flange.usda");
    let mf_path = dir.join("flange.3mf");
    let dxf_path = dir.join("flange_sec.dxf");
    std::fs::write(&step_path, &step_bytes).unwrap();

    let opts = sculta_core::convert::ConvertOptions::new();
    let rep_usda =
        sculta_cad::convert_cad_file(&step_path, &usda_path, &opts).expect("step -> usda");
    assert!(rep_usda.watertight);
    let usda_bytes = std::fs::read(&usda_path).unwrap();
    let usda_mesh = sculta_core::import::import_mesh_bytes(&usda_bytes, "usda").unwrap();
    let usda_inv = sculta_core::invariants::MeshInvariants::compute(&usda_mesh);
    assert!((usda_inv.volume / before.volume - 1.0).abs() < 0.02);

    let rep_3mf = sculta_cad::convert_cad_file(&step_path, &mf_path, &opts).expect("step -> 3mf");
    assert!(rep_3mf.watertight);
    assert_eq!(rep_3mf.target_unit, "mm");

    let mut sec_opts = sculta_core::convert::ConvertOptions::new();
    sec_opts.section_z = Some(0.0);
    let rep_dxf =
        sculta_cad::convert_cad_file(&step_path, &dxf_path, &sec_opts).expect("step -> 2d dxf");
    assert!(rep_dxf.watertight);
    let dxf = std::fs::read_to_string(&dxf_path).unwrap();
    assert!(dxf.contains("LWPOLYLINE"));

    // Multi-output CLI invocation (`sculta-cad convert flange.step -o a.glb,b.usdz --json`)
    let cli_glb = dir.join("cli.glb");
    let cli_usdz = dir.join("cli.usdz");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .args([
            "convert",
            step_path.to_str().unwrap(),
            "-o",
            &format!("{},{}", cli_glb.display(), cli_usdz.display()),
            "--json",
        ])
        .output()
        .expect("run sculta-cad convert");
    assert!(
        out.status.success(),
        "sculta-cad convert failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("valid json output");
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["outputs"].as_array().unwrap().len(), 2);
    assert!(cli_glb.exists() && cli_usdz.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn issue_682_step_import_rejects_hostile_bspline_knot_counts() {
    use sculta_cad::nurbs::{NurbsSurface, MAX_NURBS_DEGREE};
    use sculta_cad::step_import::import_step_bytes;
    use sculta_core::math::Vec3;

    // 1. Direct NurbsSurface::from_step_knots rejects giant multiplicities, overflow, and excessive degree
    //    before allocating.
    let net = vec![
        vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
        vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)],
    ];
    let err = NurbsSurface::from_step_knots(
        1,
        1,
        &[1_000_000_000, 2],
        &[0.0, 1.0],
        &[2, 2],
        &[0.0, 1.0],
        net.clone(),
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("expected knot count"), "{err}");

    let err_ov = NurbsSurface::from_step_knots(
        1,
        1,
        &[usize::MAX, 1],
        &[0.0, 1.0],
        &[2, 2],
        &[0.0, 1.0],
        net,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err_ov.contains("overflow"), "{err_ov}");

    let big_n = MAX_NURBS_DEGREE + 2;
    let big_net: Vec<Vec<Vec3>> = (0..big_n)
        .map(|i| vec![Vec3::new(i as f64, 0.0, 0.0), Vec3::new(i as f64, 1.0, 0.0)])
        .collect();
    let err_deg = NurbsSurface::from_step_knots(
        MAX_NURBS_DEGREE + 1,
        1,
        &[MAX_NURBS_DEGREE + 2, MAX_NURBS_DEGREE + 2],
        &[0.0, 1.0],
        &[2, 2],
        &[0.0, 1.0],
        big_net,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err_deg.contains("max degree"), "{err_deg}");

    // 2. Standalone hostile STEP file fails cleanly without allocating ~8 GB.
    let hostile_step = "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('hostile'),'2;1');
FILE_NAME('hostile.step','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,1.,0.));
#3=CARTESIAN_POINT('',(1.,0.,0.));
#4=CARTESIAN_POINT('',(1.,1.,0.));
#10=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#2),(#3,#4)),.UNSPECIFIED.,.F.,.F.,.F.,(1000000000,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#20=ADVANCED_FACE('',(),#10,.T.);
#30=CLOSED_SHELL('',(#20));
#40=MANIFOLD_SOLID_BREP('hostile_solid',#30);
ENDSEC;
END-ISO-10303-21;
";
    assert!(import_step_bytes(hostile_step.as_bytes()).is_err());

    // 3. Valid box STEP with one hostile B-spline face skips that face cleanly without OOM.
    let mut box_scene = sculta_core::Scene::new();
    box_scene.add_box("b", 10.0, 10.0, 10.0, Vec3::ZERO).unwrap();
    let good = String::from_utf8(box_scene.export_scene_bytes("step").unwrap()).unwrap();
    let at = good.find("=PLANE(").expect("exported box STEP has a PLANE entity");
    let end = at + good[at..].find(';').expect("statement end");
    let hostile_box = format!(
        "{}=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#990001,#990002),(#990003,#990004)),.UNSPECIFIED.,.F.,.F.,.F.,(1000000000,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.){}",
        &good[..at],
        &good[end..]
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#990001=CARTESIAN_POINT('',(0.,0.,0.));\n#990002=CARTESIAN_POINT('',(0.,1.,0.));\n#990003=CARTESIAN_POINT('',(1.,0.,0.));\n#990004=CARTESIAN_POINT('',(1.,1.,0.));\nENDSEC;\nEND-ISO-10303-21;",
    );
    let res = import_step_bytes(hostile_box.as_bytes()).expect("hostile face skipped cleanly");
    assert_eq!(
        res.skipped_faces.get("BSplineSurface").copied(),
        Some(1),
        "{:?}",
        res.skipped_faces
    );
    assert!(!res.is_watertight());
}

#[test]
fn step_import_reports_geometry_it_leaves_out() {
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "units(\"mm\")\nb = box(20, 30, 40)").expect("eval script");
    let good = String::from_utf8(scene.export_scene_bytes("step").expect("export STEP")).unwrap();
    let end = "ENDSEC;\nEND-ISO-10303-21;";
    let import = |step: &str| import_step_bytes(step.as_bytes()).expect("import STEP");
    assert_eq!(import(&good).defect_summary(), None);

    // A surface model beside the solid: one flat face and one face that names no surface.
    let beside = good.replace(end, &format!(
        "#900001=CARTESIAN_POINT('',(0.,0.,0.));\n#900002=AXIS2_PLACEMENT_3D('',#900001,$,$);\n#900003=PLANE('',#900002);\n\
         #900004=ADVANCED_FACE('',(),#900003,.T.);\n#900005=FACE('',());\n#900006=OPEN_SHELL('',(#900004,#900005));\n\
         #900007=SHELL_BASED_SURFACE_MODEL('',(#900006));\n{end}"
    ));
    let mixed = import(&beside);
    assert_eq!(
        mixed.skipped_faces,
        BTreeMap::from([("Plane".to_string(), 1), ("FACE".to_string(), 1)])
    );
    assert!(mixed.open_parts.is_empty(), "the solid itself is complete");

    // One edge on a curve kind the importer cannot follow. Two faces share it; it counts once.
    let at = good.find("=LINE(").expect("LINE entity");
    let stop = at + good[at..].find(';').expect("statement end");
    let bent = format!("{}=HYPERBOLA('',#1,1.,1.){}", &good[..at], &good[stop..]);
    let straightened = import(&bent);
    assert_eq!(
        straightened.approximated_edges,
        BTreeMap::from([("HYPERBOLA".to_string(), 1)])
    );
    let note = straightened.defect_summary().expect("defect summary");
    assert!(note.contains("1 edge curve(s) approximated (HYPERBOLA=1)"), "{note}");

    // convert still writes the file and exits 0, but says what is missing.
    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cad_convert_defects_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("mixed.step"), &beside).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .arg("convert")
        .arg(base.join("mixed.step"))
        .arg(base.join("mixed.glb"))
        .arg("--json")
        .output()
        .expect("run sculta-cad convert");
    assert_eq!(out.status.code(), Some(0));
    assert!(base.join("mixed.glb").is_file());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("warning: incomplete STEP import: 2 face(s) not tessellated"), "{stderr}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(report["warnings"].as_array().map(Vec::len), Some(1));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn step_import_of_loose_spline_surfaces_is_reported_open() {
    let step = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,1.,0.));
#3=CARTESIAN_POINT('',(1.,0.,0.));
#4=CARTESIAN_POINT('',(1.,1.,0.));
#10=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#2),(#3,#4)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#11=AXIS2_PLACEMENT_3D('',#1,$,$);
#12=PLANE('',#11);
#20=ADVANCED_FACE('',(),#10,.T.);
#21=ADVANCED_FACE('',(),#12,.T.);
#30=OPEN_SHELL('',(#20,#21));
#40=SHELL_BASED_SURFACE_MODEL('',(#30));
ENDSEC;\nEND-ISO-10303-21;\n";
    let imported = import_step_bytes(step.as_bytes()).expect("import STEP");
    assert_eq!(imported.scene.part_names(), ["nurbs_10"]);
    assert_eq!(imported.open_parts, ["nurbs_10"]);
    assert_eq!(
        imported.skipped_faces,
        BTreeMap::from([("BSplineSurface".to_string(), 1), ("Plane".to_string(), 1)])
    );
}

#[test]
fn step_import_takes_its_units_from_the_unit_context() {
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "units(\"mm\")\nc = cone(10, 4, 20)").expect("eval script");
    let good = String::from_utf8(scene.export_scene_bytes("step").expect("export STEP")).unwrap();
    let import = |step: &str| import_step_bytes(step.as_bytes()).expect("import STEP").scene;
    let edit = |from: &str, to: &str| {
        assert_eq!(good.matches(from).count(), 1, "{from}");
        good.replace(from, to)
    };
    let mm = "#9=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));";
    let height = |scene: &Scene| scene.get_part(&scene.part_names()[0]).expect("part").aabb().size().z;
    assert!((height(&import(&good)) - 20.0).abs() < 1e-6);

    // Inches, defined from the millimetre unit #9, which has the lower entity number.
    let inch = edit("((#9,#10,#11))", "((#900002,#10,#11))").replace(
        mm,
        &format!(
            "{mm}
#900001=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#9);
#900002=(CONVERSION_BASED_UNIT('INCH',#900001)LENGTH_UNIT()NAMED_UNIT(*));"
        ),
    );
    let inch = import(&inch);
    assert_eq!(inch.unit, sculta_core::Unit::Inch);
    assert!((height(&inch) - 20.0).abs() < 1e-6);

    // Decimetres have no unit of their own here, so the part is scaled to metres.
    let decimetres = import(&edit(mm, &mm.replace("MILLI", "DECI")));
    assert_eq!(decimetres.unit, sculta_core::Unit::Meter);
    assert!((height(&decimetres) - 2.0).abs() < 1e-6);

    // The same cone with its angle in degrees.
    let at = good.find("=CONICAL_SURFACE(").expect("CONICAL_SURFACE entity");
    let stop = at + good[at..].find(");").expect("statement end");
    let comma = at + good[at..stop].rfind(',').expect("angle attribute");
    let radians: f64 = good[comma + 1..stop].trim().parse().expect("angle");
    let degrees = format!("{}{}{}", &good[..=comma], radians.to_degrees(), &good[stop..]).replace(
        "#10=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));",
        "#10=(CONVERSION_BASED_UNIT('DEGREE',#900002)NAMED_UNIT(*)PLANE_ANGLE_UNIT());
#900002=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.017453292519943295),#900003);
#900003=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));",
    );
    assert!(degrees.contains("DEGREE"), "the angle unit was replaced");
    let degrees = import(&degrees);
    let mesh = degrees.get_part(&degrees.part_names()[0]).expect("part");
    let angle = mesh.surfaces.iter().find_map(|s| match s {
        sculta_core::analytic::AnalyticSurface::Cone { semi_angle, .. } => Some(*semi_angle),
        _ => None,
    });
    assert!(angle.is_some_and(|a| (a - radians).abs() < 1e-9), "{angle:?}, not {radians}");
}

#[test]
fn step_import_colours_only_the_styled_faces() {
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "units(\"mm\")\nb = box(20, 30, 40)").expect("eval script");
    let good = String::from_utf8(scene.export_scene_bytes("step").expect("export STEP")).unwrap();
    let faces: Vec<&str> = good
        .lines()
        .filter_map(|line| line.split_once("=ADVANCED_FACE(").map(|(id, _)| id))
        .collect();
    assert_eq!(faces.len(), 6);
    // Three faces share one style node; the third's plain red is overridden with blue.
    let styled = good.replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        &format!(
            "#900001=DRAUGHTING_PRE_DEFINED_COLOUR('red');
#900002=SURFACE_STYLE_USAGE(.BOTH.,#900001);
#900003=STYLED_ITEM('',(#900002),{});
#900004=STYLED_ITEM('',(#900002),{});
#900005=STYLED_ITEM('',(#900002),{});
#900006=COLOUR_RGB('sky',0.,0.,1.);
#900007=PRESENTATION_STYLE_ASSIGNMENT((#900006));
#900008=OVER_RIDING_STYLED_ITEM('',(#900007),{},#900005);
ENDSEC;
END-ISO-10303-21;",
            faces[0], faces[1], faces[2], faces[2]
        ),
    );
    let imported = import_step_bytes(styled.as_bytes()).expect("import STEP");
    let mesh = imported.scene.get_part(&imported.scene.part_names()[0]).expect("part");
    // Flat faces may be split into triangles, so compare the area of each colour.
    let mut area = BTreeMap::new();
    for face in &mesh.faces {
        let p = |i: usize| mesh.verts[face.verts[i]];
        let size: f64 = (1..face.verts.len() - 1)
            .map(|i| (p(i) - p(0)).cross(p(i + 1) - p(0)).len() * 0.5)
            .sum();
        *area.entry(mesh.materials[face.mat_id as usize].name.clone()).or_insert(0.0) += size;
    }
    let total: f64 = area.values().sum();
    assert!((total - 5200.0).abs() < 1e-3, "{area:?}");
    assert_eq!(area.len(), 3, "red, sky and uncoloured: {area:?}");
    // The box has two faces each of 600, 800 and 1200 mm2: three coloured faces leave at least 2000.
    assert!((600.0 - 1e-3..=1200.0 + 1e-3).contains(&area["sky"]), "{area:?}");
    assert!(area["red"] > 1200.0 - 1e-3, "{area:?}");
    assert!(total - area["red"] - area["sky"] > 2000.0 - 1e-3, "{area:?}");
}

#[test]
fn step_import_places_the_parts_of_an_assembly() {
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "units(\"mm\")\nb = box(2, 4, 6)").expect("eval script");
    let good = String::from_utf8(scene.export_scene_bytes("step").expect("export STEP")).unwrap();
    let at = good.find("=ADVANCED_BREP_SHAPE_REPRESENTATION(").expect("shape representation");
    let part = &good[good[..at].rfind('#').expect("entity id")..at];
    let centre = |scene: &Scene| scene.get_part(&scene.part_names()[0]).expect("part").aabb().center();
    let home = centre(&import_step_bytes(good.as_bytes()).expect("import STEP").scene);

    // #900010 is the assembly. #900005 stands at x=100, turned a quarter about z.
    let with = |links: &str| {
        let step = good.replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            &format!(
                "#900001=CARTESIAN_POINT('',(0.,0.,0.));
#900002=AXIS2_PLACEMENT_3D('',#900001,$,$);
#900003=CARTESIAN_POINT('',(100.,0.,0.));
#900004=DIRECTION('',(0.,1.,0.));
#900005=AXIS2_PLACEMENT_3D('',#900003,#900006,#900004);
#900006=DIRECTION('',(0.,0.,1.));
#900010=SHAPE_REPRESENTATION('',(#900002,#900005,#900020,#900021),#13);
{links}
ENDSEC;
END-ISO-10303-21;"
            ),
        );
        import_step_bytes(step.as_bytes()).expect("import STEP")
    };
    let related = |id: usize, item: &str| {
        format!(
            "#{id}=(REPRESENTATION_RELATIONSHIP('','',{part},#900010)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{0})SHAPE_REPRESENTATION_RELATIONSHIP());
#{0}=ITEM_DEFINED_TRANSFORMATION('','',#900002,{item});\n",
            id + 1
        )
    };
    let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-6;
    let moved = Vec3::new(100.0 - home.y, home.x, home.z);

    // One placement moves the part itself.
    let once = with(&related(900030, "#900005"));
    assert_eq!(once.defect_summary(), None);
    assert_eq!(once.scene.part_names().len(), 1);
    assert_eq!(once.scene.total_instance_count(), 0);
    assert!(near(centre(&once.scene), moved), "{:?}", centre(&once.scene));
    let size = once.scene.get_part(&once.scene.part_names()[0]).expect("part").aabb().size();
    assert!(near(size, Vec3::new(4.0, 2.0, 6.0)), "a quarter turn swaps x and y: {size:?}");

    // Two uses give two copies, by relationship and by mapped item alike.
    let mapped = format!(
        "#900020=MAPPED_ITEM('',#900022,#900002);
#900021=MAPPED_ITEM('',#900022,#900005);
#900022=REPRESENTATION_MAP(#900002,{part});"
    );
    let twice_related = [related(900030, "#900002"), related(900040, "#900005")].concat();
    for links in [twice_related, mapped] {
        let twice = with(&links);
        assert_eq!(twice.defect_summary(), None);
        let centres: Vec<Vec3> =
            twice.scene.placed_nodes().map(|node| node.world_mesh().aabb().center()).collect();
        assert_eq!(centres.len(), 2, "{links}");
        assert!(centres.iter().any(|&c| near(c, home)), "{centres:?}");
        assert!(centres.iter().any(|&c| near(c, moved)), "{centres:?}");
    }

    // A placement that cannot be read is reported.
    let lost = with(&related(900030, "#900099"));
    assert_eq!(lost.unplaced_parts, lost.scene.part_names());
    assert!(lost.defect_summary().is_some_and(|note| note.contains("unread placement")));

    // So is one whose assembly is not in the file. It adds no copy.
    let orphan = related(900030, "#900005").replace("#900010)", "#900098)");
    let orphan = with(&orphan);
    assert_eq!(orphan.unplaced_parts, orphan.scene.part_names());
    assert_eq!(orphan.scene.total_instance_count(), 0);
}

#[test]
fn the_import_tool_names_every_defect_it_reports() {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let resp = mcp::handle_request(&req).expect("tools/list response");
    let tools = resp["result"]["tools"].as_array().expect("tool list");
    let tool = tools.iter().find(|t| t["name"] == "cad_import_step").expect("cad_import_step");
    let text = tool["description"].as_str().expect("description");
    for field in ["skipped_faces", "open_parts", "approximated_edges", "unplaced_parts", "omitted_copies"] {
        assert!(text.contains(field), "{field} is missing: {text}");
    }
}

/// An assembly of a part made of `balls` spheres, each level placing the one below it twice: the
/// part stands in it 2^`levels` times.
fn doubled_assembly(levels: usize, balls: usize) -> String {
    let mut step = String::from(
        "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=AXIS2_PLACEMENT_3D('',#1,$,$);
#7=ITEM_DEFINED_TRANSFORMATION('','',#2,#2);\n",
    );
    let mut faces = Vec::new();
    for ball in 0..balls {
        let id = 10 + 4 * ball;
        step.push_str(&format!(
            "#{id}=CARTESIAN_POINT('',({}.,0.,0.));\n#{}=AXIS2_PLACEMENT_3D('',#{id},$,$);\n#{}=SPHERICAL_SURFACE('',#{},1.);\n#{}=ADVANCED_FACE('',(),#{},.T.);\n",
            5 * ball,
            id + 1,
            id + 2,
            id + 1,
            id + 3,
            id + 2
        ));
        faces.push(format!("#{}", id + 3));
    }
    step.push_str(&format!(
        "#5=CLOSED_SHELL('',({}));\n#6=MANIFOLD_SOLID_BREP('ball',#5);\n#100=SHAPE_REPRESENTATION('',(#6,#2),#8);\n",
        faces.join(",")
    ));
    for level in 101..=100 + levels {
        step.push_str(&format!("#{level}=SHAPE_REPRESENTATION('',(#2),#8);\n"));
        for copy in [1000, 2000] {
            step.push_str(&format!(
                "#{}=(REPRESENTATION_RELATIONSHIP('','',#{},#{level})REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#7));\n",
                copy + level,
                level - 1
            ));
        }
    }
    step.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    step
}

#[test]
fn step_import_keeps_the_copies_that_fit_the_scene() {
    let import = |step: &str| import_step_bytes(step.as_bytes()).expect("import STEP");

    // Within the limits nothing is left out.
    let small = import(&doubled_assembly(4, 1));
    assert_eq!(small.scene.total_instance_count(), 15);
    assert_eq!(small.defect_summary(), None);

    // 2^13 places: the instance limit allows 4,096 copies beside the part itself.
    let deep = doubled_assembly(13, 1);
    let many = import(&deep);
    assert_eq!(many.scene.part_names(), ["ball"]);
    assert_eq!(many.scene.total_instance_count(), 4096);
    assert_eq!(many.omitted_copies, 8191 - 4096);
    let note = many.defect_summary().expect("defect summary");
    assert!(note.contains("4095 copies of repeated parts left out"), "{note}");
    many.scene.check_placed_budget().expect("the kept copies can all be exported");

    // More faces per copy: the face limit comes first.
    let heavy = import(&doubled_assembly(13, 3));
    let copies = heavy.scene.total_instance_count();
    let faces = heavy.scene.get_part("ball").expect("part").faces.len();
    assert!(copies < 4096 && (copies + 1) * faces <= 1_000_000, "{copies} copies of {faces} faces");
    assert!((copies + 2) * faces > 1_000_000, "one more copy would have fitted");
    assert_eq!(heavy.omitted_copies, 8191 - copies);
    heavy.scene.check_placed_budget().expect("the kept copies can all be exported");

    // 2^40 places are counted without being worked out one by one.
    let endless = import(&doubled_assembly(40, 1));
    assert_eq!(endless.scene.total_instance_count(), 4096);
    assert_eq!(endless.omitted_copies, (1 << 40) - 4097);

    // MCP reports the count, convert warns, and import-step is strict about it.
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "cad_import_step", "arguments": { "input": deep } } });
    let resp = mcp::handle_request(&req).expect("cad_import_step response");
    let text = resp["result"]["content"][0]["text"].as_str().expect("text result");
    let body: serde_json::Value = serde_json::from_str(text).expect("JSON result");
    assert_eq!(body["omitted_copies"], 4095);

    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cad_omitted_copies_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("deep.step"), &deep).unwrap();
    let strict = std::process::Command::new(env!("CARGO_BIN_EXE_sculta-cad"))
        .arg("import-step")
        .arg(base.join("deep.step"))
        .arg("--json")
        .output()
        .expect("run sculta-cad import-step");
    assert_eq!(strict.status.code(), Some(3));
    let payload: serde_json::Value = serde_json::from_slice(&strict.stdout).expect("valid JSON");
    assert_eq!(payload["omitted_copies"], 4095);
    let opts = sculta_core::ConvertOptions::new();
    let loaded = sculta_cad::load_cad_conversion(&base.join("deep.step"), None, Dialect::Pipe, &opts)
        .expect("load for convert");
    assert!(
        loaded.warnings.iter().any(|w| w.contains("4095 copies of repeated parts left out")),
        "{:?}",
        loaded.warnings
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn step_import_loads_a_part_with_many_repeats() {
    let mut step = doubled_assembly(0, 1);
    let mut links = String::from("#101=SHAPE_REPRESENTATION('',(#2),#8);\n");
    for i in 0..2000 {
        let id = 1000 + 4 * i;
        links.push_str(&format!(
            "#{id}=CARTESIAN_POINT('',({}.,0.,0.));\n#{}=AXIS2_PLACEMENT_3D('',#{id},$,$);\n#{}=ITEM_DEFINED_TRANSFORMATION('','',#2,#{});\n#{}=(REPRESENTATION_RELATIONSHIP('','',#100,#101)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{}));\n",
            10 * (i + 1),
            id + 1,
            id + 2,
            id + 1,
            id + 3,
            id + 2
        ));
    }
    step = step.replace("ENDSEC;\nEND-ISO", &format!("{links}ENDSEC;\nEND-ISO"));
    let imported = import_step_bytes(step.as_bytes()).expect("import STEP");
    assert_eq!(imported.defect_summary(), None);
    let centres: Vec<f64> =
        imported.scene.placed_nodes().map(|node| node.world_mesh().aabb().center().x).collect();
    assert_eq!(centres.len(), 2000);
    for (i, x) in centres.iter().enumerate() {
        assert!((x - 10.0 * (i + 1) as f64).abs() < 1e-6, "copy {i} stands at x={x}");
    }
}

/// STEP text for a ball of radius 0.5 around (1, 2, 3) in the component representation #10, plus
/// `links`. Offered to place it: #30, an axis of the component at (1, 0, 0); #31 at (10, 0, 0) in
/// the assembly #11, turned so that x points along y; and #32 at (0, 0, 100) in the outer assembly
/// #12, turned so that z points along x and x along y.
fn placed_ball(links: &str) -> sculta_cad::StepImportedScene {
    let step = format!(
        "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=AXIS2_PLACEMENT_3D('',#1,$,$);
#3=CARTESIAN_POINT('',(1.,2.,3.));
#4=AXIS2_PLACEMENT_3D('',#3,$,$);
#5=SPHERICAL_SURFACE('',#4,0.5);
#6=ADVANCED_FACE('',(),#5,.T.);
#7=CLOSED_SHELL('',(#6));
#8=MANIFOLD_SOLID_BREP('ball',#7);
#10=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#8,#30),#9);
#11=SHAPE_REPRESENTATION('',(#2,#31),#9);
#12=SHAPE_REPRESENTATION('',(#32),#9);
#20=DIRECTION('',(0.,0.,1.));
#21=DIRECTION('',(0.,1.,0.));
#22=DIRECTION('',(1.,0.,0.));
#23=CARTESIAN_POINT('',(1.,0.,0.));
#24=CARTESIAN_POINT('',(10.,0.,0.));
#25=CARTESIAN_POINT('',(0.,0.,100.));
#30=AXIS2_PLACEMENT_3D('',#23,#20,#22);
#31=AXIS2_PLACEMENT_3D('',#24,#20,#21);
#32=AXIS2_PLACEMENT_3D('',#25,#22,#21);
{links}
ENDSEC;\nEND-ISO-10303-21;\n"
    );
    import_step_bytes(step.as_bytes()).expect("import STEP")
}

/// A relationship `#id` that places one representation in another by two axes.
fn placing(id: usize, reps: &str, axes: &str) -> String {
    format!(
        "#{id}=(REPRESENTATION_RELATIONSHIP('','',{reps})REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{0})SHAPE_REPRESENTATION_RELATIONSHIP());
#{0}=ITEM_DEFINED_TRANSFORMATION('','',{axes});\n",
        id + 1
    )
}

fn assert_centre(imported: &sculta_cad::StepImportedScene, expected: Vec3, what: &str) {
    assert_eq!(imported.defect_summary(), None, "{what}");
    let centre = imported.scene.get_part("ball").expect("part").aabb().center();
    assert!((centre - expected).len() < 1e-6, "{what}: {centre:?}, not {expected:?}");
}

#[test]
fn probe_and_cnc_check_cover_the_copies() {
    // One ball at home and one placed at (8, 0, 3).
    let links = [placing(40, "#10,#11", "#2,#2"), placing(50, "#10,#11", "#30,#31")].concat();
    let mut scene = placed_ball(&links).scene;
    assert_eq!(scene.total_instance_count(), 1);
    let near = |v: [f64; 3], x: f64, y: f64, z: f64| (Vec3::new(v[0], v[1], v[2]) - Vec3::new(x, y, z)).len() < 1e-6;
    for (query, part, x, y) in [([1.0, 2.0, 9.0], "ball", 1.0, 2.0), ([8.0, 0.0, 9.0], "ball_copy", 8.0, 0.0)] {
        let hit = probe_scene_surface(&scene, query, None).expect("probe");
        assert_eq!(hit.part, part);
        assert!(near(hit.closest_point, x, y, 3.5), "{:?}", hit.closest_point);
        match hit.surface {
            ProbedSurfaceKind::Sphere { center, .. } => assert!(near(center, x, y, 3.0), "{center:?}"),
            other => panic!("not a sphere: {other:?}"),
        }
    }

    // The copy is the same job as the part. A set with a mesh of its own is one more.
    let audit = |scene: &Scene| audit_cnc_scene(scene, CncOptions::default()).expect("audit").len();
    assert_eq!(audit(&scene), 1);
    let pin = sculta_core::primitives::make_box(1.0, 1.0, 5.0, 1);
    let places = [20.0, 30.0, 40.0].map(|x| sculta_core::instancing::Trs::from_translation(Vec3::new(x, 0.0, 0.0)));
    scene.add_instances("pin", pin, places.to_vec(), None).expect("instances");
    assert_eq!(audit(&scene), 2);
}

#[test]
fn step_import_reads_every_layout_of_a_placement() {
    // #30 onto #31 takes (1, 2, 3) to (0, 2, 3) from the component's axis. The quarter turn makes
    // that (-2, 0, 3), and the assembly's axis adds (10, 0, 0).
    let placed = Vec3::new(8.0, 0.0, 3.0);
    let component_first = placing(40, "#10,#11", "#30,#31");
    assert_centre(&placed_ball(&component_first), placed, "item_1 belongs to the component");
    let swapped_axes = placing(40, "#10,#11", "#31,#30");
    assert_centre(&placed_ball(&swapped_axes), placed, "the axes are listed the other way round");

    // The assembly is listed first, and only the product structure says which is the component.
    let product_structure = "#60=SHAPE_DEFINITION_REPRESENTATION(#61,#10);
#61=PRODUCT_DEFINITION_SHAPE('','',#62);
#62=PRODUCT_DEFINITION('design','',$,$);
#63=PRODUCT_DEFINITION('design','',$,$);
#64=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','ball','',#63,#62,$);
#65=PRODUCT_DEFINITION_SHAPE('','',#64);
#66=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#40,#65);";
    let assembly_first = format!("{}{product_structure}", placing(40, "#11,#10", "#31,#30"));
    assert_centre(&placed_ball(&assembly_first), placed, "the assembly is listed first");
}

#[test]
fn step_import_composes_nested_placements() {
    // The inner level gives (8, 0, 3). The outer one sends x to y, y to z and z to x, which makes
    // that (3, 8, 0), and adds (0, 0, 100).
    let nested = [placing(40, "#10,#11", "#30,#31"), placing(50, "#11,#12", "#2,#32")].concat();
    assert_centre(&placed_ball(&nested), Vec3::new(3.0, 8.0, 100.0), "two levels");
}
