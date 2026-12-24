use sculta_core::export::write_stl_binary_bytes;
use sculta_core::import::import_mesh_bytes;
use sculta_core::scene::Scene;
use sculta_lang::{eval_script, Dialect};
use sculta_print::{
    compute_checked_pose, default_material_for_printer, export_3mf_bytes, get_printer,
    load_sculta_script, mcp, resolve_bore_fit, verify_spec_on_mesh, BoreOrientation,
    CalibrationStatus, DfmCheckStatus, DfmOptions, Export3mfOptions, FeatureCheckStatus,
    FitCalibrationProfile, PlacementMode, SpecContract, SpecEvalContext,
};
use serde_json::json;
use std::process::Command;

#[test]
fn issue_876_fixed_placement_nozzle_reach_and_3mf_pose() {
    let x2d = get_printer("bambu_x2d").expect("bambu_x2d");
    let x2d_dual = get_printer("bambu_x2d_dual").expect("bambu_x2d_dual");
    let pla = default_material_for_printer(x2d);

    let load_box_at = |x: f64| {
        load_sculta_script(
            &format!("units(\"mm\")\npart = box(20, 20, 5, at=({x}, 100, 2.5))"),
            "edge",
        )
        .expect("eval box")
    };

    let fixed_opts = DfmOptions {
        placement: PlacementMode::Fixed,
        ..Default::default()
    };
    let auto_opts = DfmOptions {
        placement: PlacementMode::Auto,
        ..Default::default()
    };

    // X = 0..20 passes primary X2D in fixed mode.
    let edge = load_box_at(10.0);
    let rep_primary = edge.audit(x2d, pla, &fixed_opts);
    assert!(rep_primary.printable, "{:?}", rep_primary.issues);
    assert_eq!(rep_primary.checked_pose.mode, PlacementMode::Fixed);
    assert_eq!(rep_primary.checked_pose.translation_mm, [0.0, 0.0, 0.0]);
    assert!(rep_primary.checked_pose.transform_3mf.is_none());

    // X = 0..20 passes dual in auto mode, and reports the non-zero auto translation.
    let rep_dual_auto = edge.audit(x2d_dual, pla, &auto_opts);
    assert!(rep_dual_auto.printable, "{:?}", rep_dual_auto.issues);
    assert_eq!(rep_dual_auto.checked_pose.mode, PlacementMode::Auto);
    assert!(rep_dual_auto.checked_pose.translation_mm[0] > 20.5);
    assert!(rep_dual_auto.checked_pose.transform_3mf.is_some());

    // X = 0..20 fails dual in fixed mode (outside shared envelope X >= 20.5 mm).
    let rep_dual_fixed = edge.audit(x2d_dual, pla, &fixed_opts);
    assert!(!rep_dual_fixed.printable);
    assert_eq!(
        rep_dual_fixed.checks.get("build_volume"),
        Some(&DfmCheckStatus::Fail)
    );

    // Dual fixed boundary from #876: center at X=30.4 (min X=20.4) fails; X=30.5 (min X=20.5) passes.
    let rep_30_4 = load_box_at(30.4).audit(x2d_dual, pla, &fixed_opts);
    assert!(!rep_30_4.printable, "center X=30.4 (min 20.4) must fail dual");
    let rep_30_5 = load_box_at(30.5).audit(x2d_dual, pla, &fixed_opts);
    assert!(
        rep_30_5.printable,
        "center X=30.5 (min 20.5) must pass dual: {:?}",
        rep_30_5.issues
    );

    // Negative X coordinates (center X=-5 => min X=-15) must fail fixed mode even on primary X2D.
    let rep_neg = load_box_at(-5.0).audit(x2d, pla, &fixed_opts);
    assert!(!rep_neg.printable, "negative coordinates must fail fixed mode");
    assert_eq!(
        rep_neg.checks.get("build_volume"),
        Some(&DfmCheckStatus::Fail)
    );

    // 3MF export with checked auto pose embeds `<item ... transform="1 0 0 0 1 0 0 0 1 dx dy dz"/>`.
    let mesh = edge.to_merged_mesh();
    let bb = mesh.aabb();
    let pose = compute_checked_pose(bb.min.to_array(), bb.max.to_array(), x2d_dual, &auto_opts);
    let expected_tf = pose.transform_3mf.clone().expect("non-identity transform");
    let opts_3mf = Export3mfOptions {
        build_transform_mm: Some(pose.translation_mm),
        include_thumbnail: false,
        ..Default::default()
    };
    let bytes = export_3mf_bytes(&mesh, x2d_dual, pla, &opts_3mf).expect("export 3mf");
    let rt = import_mesh_bytes(&bytes, "3mf").expect("roundtrip 3mf");
    let rt_bb = rt.aabb();
    assert!(
        (rt_bb.min.x - pose.checked_bbox_min_mm[0]).abs() < 1e-3
            && (rt_bb.min.y - pose.checked_bbox_min_mm[1]).abs() < 1e-3
            && (rt_bb.min.z - pose.checked_bbox_min_mm[2]).abs() < 1e-3,
        "3MF round-trip bbox {:?}..{:?} must match checked pose {:?}..{:?} (transform='{expected_tf}')",
        rt_bb.min,
        rt_bb.max,
        pose.checked_bbox_min_mm,
        pose.checked_bbox_max_mm
    );
}

#[test]
fn issue_881_bore_spec_position_diameter_through_blind_and_1to1_matching() {
    let build_stl_mesh = |script: &str| {
        let mut s = Scene::new();
        eval_script(&mut s, Dialect::Pipe, script).expect("eval");
        let p = s.get_part("part").expect("part");
        let stl = write_stl_binary_bytes(p).expect("stl");
        import_mesh_bytes(&stl, "stl").expect("reload stl")
    };

    let spec = SpecContract::from_json_str(
        r#"{
            "units": "mm",
            "bores": [
                {
                    "id": "mount_a",
                    "axis": "z",
                    "center_mm": [5.0, 4.0],
                    "pos_tol_mm": 0.05,
                    "diameter_mm": 6.0,
                    "diameter_tol_mm": 0.05,
                    "kind": "through",
                    "required": true
                }
            ]
        }"#,
    )
    .expect("valid spec");

    // 1. Correct STL plate (Ø6 through hole at (5, 4)) passes.
    let good = build_stl_mesh("units(\"mm\")\npart = box(40,30,6,z0=0) | cut(cyl(3,10,at=(5,4,3)))");
    let r_good = verify_spec_on_mesh(&good, &spec, None);
    assert!(r_good.passed, "expected pass: {r_good:?}");
    assert_eq!(r_good.passed_count, 1);
    assert_eq!(r_good.failed_count, 0);
    assert_eq!(r_good.unchecked_count, 0);

    // 2. Misplaced hole at (7, 4) fails and reports ~2 mm X error.
    let shifted =
        build_stl_mesh("units(\"mm\")\npart = box(40,30,6,z0=0) | cut(cyl(3,10,at=(7,4,3)))");
    let r_shift = verify_spec_on_mesh(&shifted, &spec, None);
    assert!(!r_shift.passed);
    let f = &r_shift.features[0];
    assert_eq!(f.id, "mount_a");
    assert_eq!(f.status, FeatureCheckStatus::Fail);
    assert_eq!(f.units, "mm");
    let errs = f.errors.as_ref().expect("errors");
    assert!((errs.delta_mm[0] - 2.0).abs() < 0.05, "expected +2 mm X delta, got {:?}", errs.delta_mm);
    assert!((errs.position_error_mm - 2.0).abs() < 0.05);

    // 3. Blind pocket at (5, 4) (depth 4 mm in 6 mm plate) fails `through` requirement,
    //    and passes a matching `blind` depth requirement.
    let blind = build_stl_mesh(
        "units(\"mm\")\npart = box(40,30,6,z0=0) | cut(cyl(3,6,z0=2,at=(5,4,0)))",
    );
    let r_blind_vs_through = verify_spec_on_mesh(&blind, &spec, None);
    assert!(!r_blind_vs_through.passed);
    let fb = &r_blind_vs_through.features[0];
    assert_eq!(fb.status, FeatureCheckStatus::Fail);
    assert!(!fb.measured.as_ref().expect("measured").through);
    assert!(fb.reason.as_deref().unwrap_or("").contains("blind"));

    let blind_spec = SpecContract::from_json_str(
        r#"{
            "units": "mm",
            "bores": [
                {
                    "id": "pocket_a",
                    "axis": "z",
                    "center_mm": [5.0, 4.0],
                    "pos_tol_mm": 0.05,
                    "diameter_mm": 6.0,
                    "diameter_tol_mm": 0.05,
                    "kind": "blind",
                    "depth_mm": 4.0,
                    "depth_tol_mm": 0.1
                }
            ]
        }"#,
    )
    .expect("blind spec");
    let r_blind_ok = verify_spec_on_mesh(&blind, &blind_spec, None);
    assert!(r_blind_ok.passed, "expected blind spec pass: {r_blind_ok:?}");

    // 4. Two requirements cannot both be satisfied by the same measured hole.
    let dup_spec = SpecContract::from_json_str(
        r#"{
            "units": "mm",
            "bores": [
                { "id": "h1", "axis": "z", "center_mm": [5.0, 4.0], "diameter_mm": 6.0 },
                { "id": "h2", "axis": "z", "center_mm": [5.0, 4.0], "diameter_mm": 6.0 }
            ]
        }"#,
    )
    .expect("dup spec");
    let r_dup = verify_spec_on_mesh(&good, &dup_spec, None);
    assert!(!r_dup.passed);
    assert_eq!(r_dup.passed_count, 1);
    assert_eq!(r_dup.failed_count, 1);

    // 5. Empty mesh reports `unchecked` with an explicit reason (never conflated with pass).
    let empty = sculta_core::PolyMesh::new();
    let r_empty = verify_spec_on_mesh(&empty, &spec, None);
    assert!(!r_empty.passed);
    assert_eq!(r_empty.unchecked_count, 1);
    assert_eq!(r_empty.features[0].status, FeatureCheckStatus::Unchecked);
    assert!(!r_empty.unchecked[0].reason.is_empty());
}

#[test]
fn issue_882_measured_fit_allowances_and_orientation_isolation() {
    let profile = FitCalibrationProfile::from_json_str(
        r#"{
            "units": "mm",
            "entries": [
                {
                    "printer": "bambu_p1s",
                    "nozzle_mm": 0.4,
                    "material": "PLA",
                    "orientation": "vertical",
                    "bore_undersize_diameter_mm": 0.20,
                    "notes": "coupon #12 vertical bore undersize"
                },
                {
                    "printer": "bambu_x1c",
                    "nozzle_mm": 0.4,
                    "material": "PLA",
                    "orientation": "vertical",
                    "bore_undersize_diameter_mm": 0.0
                }
            ]
        }"#,
    )
    .expect("valid profile");

    // 1. Exact #882 example: 10.00 shaft + 0.15 radial clearance => 10.30 target bore;
    //    +0.20 vertical diametral undersize => 10.50 cutter.
    let v_cal = resolve_bore_fit(
        Some(&profile),
        "bambu_p1s",
        0.4,
        "PLA",
        BoreOrientation::Vertical,
        10.0,
        0.15,
    )
    .expect("resolve vertical");
    assert_eq!(v_cal.calibration_status, CalibrationStatus::Calibrated);
    assert!((v_cal.nominal_shaft_diameter_mm - 10.0).abs() < 1e-12);
    assert!((v_cal.radial_clearance_mm - 0.15).abs() < 1e-12);
    assert!((v_cal.target_finished_bore_diameter_mm - 10.30).abs() < 1e-12);
    assert_eq!(v_cal.diametral_correction_mm, Some(0.20));
    assert!((v_cal.compensated_cutter_diameter_mm - 10.50).abs() < 1e-12);

    // 2. Zero compensation entry yields 10.30 cutter with Calibrated status.
    let v_zero = resolve_bore_fit(
        Some(&profile),
        "bambu_x1c",
        0.4,
        "PLA",
        BoreOrientation::Vertical,
        10.0,
        0.15,
    )
    .expect("resolve zero");
    assert_eq!(v_zero.calibration_status, CalibrationStatus::Calibrated);
    assert_eq!(v_zero.diametral_correction_mm, Some(0.0));
    assert!((v_zero.compensated_cutter_diameter_mm - 10.30).abs() < 1e-12);

    // 3. Horizontal bore NEVER silently inherits vertical calibration!
    let h_miss = resolve_bore_fit(
        Some(&profile),
        "bambu_p1s",
        0.4,
        "PLA",
        BoreOrientation::Horizontal,
        10.0,
        0.15,
    )
    .expect("resolve horizontal");
    assert_eq!(h_miss.calibration_status, CalibrationStatus::Missing);
    assert_eq!(h_miss.diametral_correction_mm, None);
    assert!((h_miss.target_finished_bore_diameter_mm - 10.30).abs() < 1e-12);
    assert!((h_miss.compensated_cutter_diameter_mm - 10.30).abs() < 1e-12);
    assert!(h_miss.note.as_deref().unwrap_or("").contains("missing calibration"));

    // 4. End-to-end calibrated bore spec verification on an exported mesh cut at Ø10.50 mm.
    let mut s = Scene::new();
    eval_script(
        &mut s,
        Dialect::Pipe,
        "units(\"mm\")\npart = box(30,30,8,z0=0) | cut(cyl(5.25,12,at=(0,0,4)))",
    )
    .expect("eval");
    let mesh = s.get_part("part").expect("part");
    let cal_spec = SpecContract::from_json_str(
        r#"{
            "units": "mm",
            "bores": [
                {
                    "id": "bearing_bore",
                    "axis": "z",
                    "center_mm": [0.0, 0.0],
                    "nominal_shaft_diameter_mm": 10.0,
                    "radial_clearance_mm": 0.15,
                    "diameter_tol_mm": 0.05
                }
            ]
        }"#,
    )
    .expect("cal spec");
    let ctx = SpecEvalContext {
        printer_id: "bambu_p1s",
        nozzle_mm: 0.4,
        material_id: "PLA",
        calibration: Some(&profile),
    };
    let rep = verify_spec_on_mesh(mesh, &cal_spec, Some(ctx));
    assert!(rep.passed, "calibrated 10.50 mm cutter bore must pass: {rep:?}");
    let fit = rep.features[0].fit.as_ref().expect("fit report");
    assert!((fit.target_finished_bore_diameter_mm - 10.30).abs() < 1e-12);
    assert!((fit.compensated_cutter_diameter_mm - 10.50).abs() < 1e-12);
}

#[test]
fn cli_and_mcp_parity_for_placement_spec_and_calibration() {
    // MCP print_check with placement=fixed fails on X=0..20 for bambu_x2d_dual.
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "print_check",
            "arguments": {
                "input": "units(\"mm\")\npart = box(20,20,5,at=(10,100,2.5))",
                "printer": "bambu_x2d_dual",
                "placement": "fixed"
            }
        }
    });
    let resp = mcp::handle_jsonrpc_value(&req).expect("mcp resp");
    let text = resp["result"]["content"][0]["text"].as_str().expect("text");
    let body: serde_json::Value = serde_json::from_str(text).expect("json");
    assert_eq!(body["printable"], false);
    assert_eq!(body["checked_pose"]["mode"], "fixed");

    // MCP print_check with inline spec catches misplaced bore.
    let req_spec = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "print_check",
            "arguments": {
                "input": "units(\"mm\")\npart = box(40,30,6,z0=0) | cut(cyl(3,10,at=(7,4,3)))",
                "printer": "bambu_x2d",
                "spec": {
                    "units": "mm",
                    "bores": [{
                        "id": "m1",
                        "axis": "z",
                        "center_mm": [5.0, 4.0],
                        "diameter_mm": 6.0,
                        "pos_tol_mm": 0.05,
                        "diameter_tol_mm": 0.05,
                        "kind": "through"
                    }]
                }
            }
        }
    });
    let resp_spec = mcp::handle_jsonrpc_value(&req_spec).expect("mcp spec resp");
    let text_spec = resp_spec["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    let body_spec: serde_json::Value = serde_json::from_str(text_spec).expect("json");
    assert_eq!(body_spec["printable"], false);
    assert_eq!(body_spec["spec_report"]["passed"], false);
    assert_eq!(body_spec["spec_report"]["features"][0]["id"], "m1");

    // MCP print_profiles with fit query + inline calibration.
    let req_fit = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "print_profiles",
            "arguments": {
                "printer": "bambu_p1s",
                "material": "PLA",
                "nozzle": 0.4,
                "calibration": {
                    "units": "mm",
                    "entries": [{
                        "printer": "bambu_p1s",
                        "nozzle_mm": 0.4,
                        "material": "PLA",
                        "orientation": "vertical",
                        "bore_undersize_diameter_mm": 0.20
                    }]
                },
                "fit": {
                    "nominal_shaft_diameter_mm": 10.0,
                    "radial_clearance_mm": 0.15,
                    "orientation": "vertical"
                }
            }
        }
    });
    let resp_fit = mcp::handle_jsonrpc_value(&req_fit).expect("mcp fit resp");
    let text_fit = resp_fit["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    let body_fit: serde_json::Value = serde_json::from_str(text_fit).expect("json");
    assert_eq!(body_fit["calibration_status"], "calibrated");
    assert_eq!(body_fit["target_finished_bore_diameter_mm"], 10.3);
    assert_eq!(body_fit["compensated_cutter_diameter_mm"], 10.5);

    // CLI binary smoke: `sculta-print fit --shaft 10 --clearance 0.15 --orientation horizontal --json`
    let bin = env!("CARGO_BIN_EXE_sculta-print");
    let out = Command::new(bin)
        .args([
            "fit",
            "--shaft",
            "10.0",
            "--clearance",
            "0.15",
            "--orientation",
            "horizontal",
            "--json",
        ])
        .output()
        .expect("run sculta-print fit");
    assert!(out.status.success());
    let fit_json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("fit json");
    assert_eq!(fit_json["calibration_status"], "missing");
    assert_eq!(fit_json["target_finished_bore_diameter_mm"], 10.3);
    assert_eq!(fit_json["compensated_cutter_diameter_mm"], 10.3);
}

/// Runs `script`, saves its `part` as STL and reads that back, as `sculta-print check` would see it.
fn stl_part(script: &str) -> sculta_core::PolyMesh {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, &format!("units(\"mm\")\n{script}")).expect("eval");
    let stl = write_stl_binary_bytes(s.get_part("part").expect("part")).expect("stl");
    import_mesh_bytes(&stl, "stl").expect("reload stl")
}

/// Checks `mesh` against a spec holding only `bores` (JSON objects, comma-separated).
fn check_bores(mesh: &sculta_core::PolyMesh, bores: &str) -> sculta_print::SpecReport {
    let spec = SpecContract::from_json_str(&format!("{{\"bores\": [{bores}]}}")).expect("valid spec");
    verify_spec_on_mesh(mesh, &spec, None)
}

#[test]
fn blind_depth_is_measured_from_the_mouth_of_the_hole() {
    let at_depth = |mesh: &sculta_core::PolyMesh, depth: f64| {
        check_bores(mesh, &format!(
            r#"{{"id": "h", "center_mm": [5, 4], "diameter_mm": 6, "kind": "blind", "depth_mm": {depth}, "depth_tol_mm": 0.05}}"#
        ))
    };
    // A 2 mm deep hole in a face that lies 3 mm below the top of the part.
    let stepped = stl_part("part = box(40,30,6,z0=0) | add(box(10,30,6,at=(-15,0,6))) | cut(cyl(3,4,at=(5,4,6)))");
    let r = at_depth(&stepped, 2.0);
    assert!(r.passed, "{r:?}");
    assert!(!at_depth(&stepped, 5.0).passed, "a 2 mm deep hole passed as 5 mm");
    // The chamfer of a mouth and the drill point of a floor belong to the depth.
    let drilled = stl_part(
        "part = box(40,30,10,z0=0) | cut(cyl(3,4,z0=5.5,at=(5,4,0))) \
         | cut(cone(3,3.5,0.5,z0=9.5,at=(5,4,0))) | cut(cone(0.01,3,1.5,z0=4,at=(5,4,0)))",
    );
    let r = at_depth(&drilled, 6.0);
    assert!(r.passed, "{r:?}");
}

#[test]
fn a_through_hole_stays_through_when_the_part_goes_on_beyond_it() {
    // A U-shaped bracket: the hole is in the lower arm, the upper arm is solid.
    let bracket = stl_part(
        "part = box(40,30,4,z0=0) | add(box(4,30,24,z0=0,at=(-18,0,0))) | add(box(40,30,4,z0=20)) \
         | cut(cyl(3,10,at=(5,4,2)))",
    );
    let r = check_bores(&bracket, r#"{"id": "h", "center_mm": [5, 4], "diameter_mm": 6}"#);
    assert!(r.passed, "{r:?}");
}

#[test]
fn holes_are_matched_by_size_and_required_entries_come_first() {
    let counterbored = stl_part("part = box(40,30,10,z0=0) | cut(cyl(3,30,at=(5,4,0))) | cut(cyl(5,8,at=(5,4,10)))");
    let small = r#"{"id": "small", "center_mm": [5, 4], "diameter_mm": 6}"#;
    let large = r#"{"id": "large", "center_mm": [5, 4], "diameter_mm": 10, "kind": "blind", "depth_mm": 4}"#;
    for bores in [format!("{small},{large}"), format!("{large},{small}")] {
        let r = check_bores(&counterbored, &bores);
        assert!(r.passed, "{r:?}");
    }
}

#[test]
fn an_optional_entry_does_not_take_the_hole_of_a_required_one() {
    let small = r#"{"id": "small", "center_mm": [5, 4], "diameter_mm": 6}"#;
    let plate = stl_part("part = box(40,30,6,z0=0) | cut(cyl(3,20,at=(5,4,0)))");
    let optional = r#"{"id": "spare", "center_mm": [5, 4], "diameter_mm": 6, "required": false}"#;
    let r = check_bores(&plate, &format!("{optional},{small}"));
    assert!(r.passed, "{r:?}");
}

#[test]
fn a_notch_an_oval_and_a_tilted_hole_fail_a_round_hole_requirement() {
    let notched = stl_part("part = box(40,30,6,z0=0) | cut(cyl(3,20,at=(20,4,0)))");
    let notch = r#""id": "h", "center_mm": [20, 4], "diameter_mm": 6"#;
    let r = check_bores(&notched, &format!("{{{notch}}}"));
    assert!(!r.passed, "a half-round notch passed as a hole: {r:?}");
    let r = check_bores(&notched, &format!("{{{notch}, \"min_arc_deg\": 170}}"));
    assert!(r.passed, "a spec can ask for a notch: {r:?}");

    let ten = r#"{"id": "h", "center_mm": [0, 0], "diameter_mm": 10}"#;
    let mut plate = stl_part("part = box(40,30,6,z0=0) | cut(cyl(5,20))");
    assert!(check_bores(&plate, ten).passed);
    for v in &mut plate.verts {
        if v.x.hypot(v.y) < 6.0 {
            (v.x, v.y) = (v.x * 1.02, v.y * 0.98);
        }
    }
    let r = check_bores(&plate, ten);
    assert!(!r.passed, "a 10.2 x 9.8 mm oval passed as 10 +-0.05 mm: {r:?}");

    let six = r#"{"id": "h", "center_mm": [0, 0], "diameter_mm": 6}"#;
    let tilted = |deg: f64| stl_part(&format!("part = box(40,30,6) | cut(cyl(3,30) | rot(0,{deg},0))"));
    let r = check_bores(&tilted(0.5), six);
    assert!(r.passed, "{r:?}");
    let r = check_bores(&tilted(7.0), six);
    assert!(!r.passed, "a hole tilted by 7 degrees passed: {r:?}");
}

#[test]
fn a_misspelt_spec_key_is_an_error() {
    let hole = r#""id": "h", "center_mm": [0, 0], "diameter_mm": 6"#;
    for spec in [
        format!(r#"{{"bores": [{{{hole}}}], "bbox": {{"size_mm": [1, 1, 1]}}}}"#),
        format!(r#"{{"bores": [{{{hole}, "kind": "blind", "depth": 4}}]}}"#),
        r#"{"bbox_mm": {"size_mm": [1, 1, 1], "tol": 0.1}}"#.to_string(),
    ] {
        assert!(SpecContract::from_json_str(&spec).is_err(), "accepted {spec}");
        let value = serde_json::from_str(&spec).expect("json");
        assert!(SpecContract::from_value(&value).is_err(), "accepted {spec} as an object");
    }
}

#[test]
fn every_hole_of_a_plate_with_many_holes_is_seen() {
    let big: Vec<String> = (0..40).map(|i| format!("({},{},0)", (i % 10) * 10 - 45, (i / 10) * 10 - 15)).collect();
    let plate = stl_part(&format!(
        "part = box(120,60,4,z0=0) | cut(cyl(3,20), at=[{}]) | cut(cyl(1,20,at=(55,25,0)))",
        big.join(",")
    ));
    let r = check_bores(&plate, r#"{"id": "smallest", "center_mm": [55, 25], "diameter_mm": 2}"#);
    assert!(r.passed, "{r:?}");
    assert_eq!(r.detected_bore_count, 41);
}

#[test]
fn an_oversized_spec_or_calibration_file_is_refused() {
    // Valid JSON followed by 2 MB of blanks: only the size is wrong.
    let dir = std::env::temp_dir().join(format!("sculta-print-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let path = dir.join("big.json");
    let blanks = " ".repeat(2_000_000);
    let spec = r#"{"bbox_mm": {"size_mm": [1, 1, 1]}}"#;
    std::fs::write(&path, format!("{spec}{blanks}")).expect("spec");
    let spec_err = SpecContract::from_path(&path).expect_err("oversized spec");
    std::fs::write(&path, format!(r#"{{"units": "mm", "entries": []}}{blanks}"#)).expect("calibration");
    let cal_err = FitCalibrationProfile::from_path(&path).expect_err("oversized calibration");
    std::fs::remove_dir_all(&dir).expect("clean up");
    assert!(spec_err.contains("exceeds"), "{spec_err}");
    assert!(cal_err.contains("exceeds"), "{cal_err}");
}

#[test]
fn the_floor_of_a_hole_ends_where_another_hole_starts() {
    let depth_of = |cuts: &str, diameter: f64| {
        let part = stl_part(&format!("part = box(40,30,20,z0=0) {cuts}"));
        let spec = format!(r#"{{"id": "h", "center_mm": [5, 4], "diameter_mm": {diameter}, "kind": "blind", "depth_mm": 4, "depth_tol_mm": 0.05}}"#);
        let r = check_bores(&part, &spec);
        assert!(r.passed, "{cuts}: {r:?}");
    };
    // A step of 0.2 mm around a through hole.
    depth_of("| cut(cyl(5,8,z0=16,at=(5,4,0),segs=64)) | cut(cyl(4.8,40,at=(5,4,0),segs=64))", 10.0);
    // A chamfered floor, 0.4 mm; a pilot hole 5 mm below a counterbore's floor; a narrow step
    // around a through hole; a round (ball) end.
    depth_of("| cut(cyl(3,4,z0=16.4,at=(5,4,0))) | cut(cone(2.6,3,0.4,z0=16,at=(5,4,0)))", 6.0);
    depth_of("| cut(cyl(5,8,z0=16,at=(5,4,0))) | cut(cyl(2,8,z0=11,at=(5,4,0)))", 10.0);
    depth_of("| cut(cyl(6,8,z0=16,at=(5,4,0))) | cut(cyl(5,40,at=(5,4,0)))", 12.0);
    depth_of("| cut(cyl(2,8,z0=18,at=(5,4,0))) | cut(sphere(2,segs=32,rings=16,at=(5,4,18)))", 4.0);
}

#[test]
fn a_failed_entry_reports_the_hole_of_its_own_size() {
    let counterbored = stl_part("part = box(40,30,10,z0=0) | cut(cyl(3,30,at=(5,4,0))) | cut(cyl(5,8,at=(5,4,10)))");
    let r = check_bores(&counterbored, r#"{"id": "h", "center_mm": [5, 4], "diameter_mm": 10, "kind": "blind", "depth_mm": 5}"#);
    let measured = r.features[0].measured.as_ref().expect("a measured hole");
    assert!((measured.diameter_mm - 10.0).abs() < 0.05 && (measured.depth_mm - 4.0).abs() < 0.05, "{r:?}");
}

#[test]
fn a_part_just_behind_a_through_hole_does_not_close_it() {
    let mesh = stl_part("part = box(40,30,4,z0=0) | cut(cyl(5,20,at=(5,4,0))) | add(box(40,30,4,z0=-4.2))");
    let r = check_bores(&mesh, r#"{"id": "h", "center_mm": [5, 4], "diameter_mm": 10}"#);
    assert!(r.passed, "{r:?}");
}

#[test]
fn a_sloped_floor_closes_a_hole() {
    // The floor rises by 5 degrees across a 10 mm hole.
    let mesh = stl_part("part = box(40,30,20,z0=0) | cut(cyl(5,10,z0=13,at=(5,4,0)) | cut(box(30,30,10) | rot(0,5,0) | move(5,4,9.5)))");
    let r = check_bores(&mesh, r#"{"id": "h", "center_mm": [5, 4], "diameter_mm": 10}"#);
    assert!(!r.passed, "a blind hole passed as through: {r:?}");
}

#[test]
fn a_missing_hole_does_not_take_the_report_of_another() {
    let mesh = stl_part("part = box(60,30,6,z0=0) | cut(cyl(3.25,20))");
    let r = check_bores(&mesh, r#"{"id": "gone", "center_mm": [20, 0], "diameter_mm": 6}, {"id": "wide", "center_mm": [0, 0], "diameter_mm": 6}"#);
    assert!(r.features[0].measured.is_none(), "{r:?}");
    assert!((r.features[1].measured.as_ref().expect("the 6.5 mm hole").diameter_mm - 6.5).abs() < 0.05, "{r:?}");
}

#[test]
fn a_hole_that_is_blocked_or_sealed_fails_both_kinds() {
    let hole = |d: u32, rest: &str| format!(r#"{{"id": "h", "center_mm": [5, 4], "diameter_mm": {d}{rest}}}"#);
    for (d, depth, script) in [
        // Two pockets drilled towards each other, with 1 mm left between them.
        (6, 10.0, "part = box(40,30,10) | cut(cyl(3,5,at=(5,4,3))) | cut(cyl(3,5,at=(5,4,-3)))"),
        // The same with one pocket deeper than the other.
        (6, 10.0, "part = box(40,30,10) | cut(cyl(3,8,at=(5,4,3))) | cut(cyl(3,2,at=(5,4,-4.5)))"),
        // Half the exit covered by a plate, from either side.
        (10, 10.0, "part = box(40,30,10) | cut(cyl(5,12,at=(5,4,0))) | add(box(15,30,2,at=(-2.5,0,-5.9)))"),
        (10, 10.0, "part = box(40,30,10) | cut(cyl(5,12,at=(5,4,0))) | add(box(15,30,2,at=(12.5,0,-5.9)))"),
        // No opening at all.
        (6, 6.0, "part = box(40,30,10) | cut(cyl(3,6,at=(5,4,0)))"),
    ] {
        let mut scene = Scene::new();
        eval_script(&mut scene, Dialect::Pipe, &format!("units(\"mm\")\n{script}")).expect(script);
        let mesh = scene.get_part("part").expect(script);
        for rest in [String::new(), format!(r#", "kind": "blind", "depth_mm": {depth}"#)] {
            assert!(!check_bores(mesh, &hole(d, &rest)).passed, "{script} {rest}");
        }
    }
}

#[test]
fn a_wider_cross_hole_does_not_open_a_blind_hole() {
    let mut scene = Scene::new();
    let script = "part = box(40,30,30) | cut(cyl(3,20,at=(5,4,5))) | cut(cyl(4,60,axis=\"x\",at=(0,4,5)))";
    eval_script(&mut scene, Dialect::Pipe, &format!("units(\"mm\")\n{script}")).expect(script);
    let mesh = scene.get_part("part").expect(script);
    let hole = |rest: &str| format!(r#"{{"id": "h", "center_mm": [5, 4], "diameter_mm": 6{rest}}}"#);
    assert!(!check_bores(mesh, &hole(r#", "kind": "through""#)).passed);
}

#[test]
fn ordinary_through_holes_pass() {
    for script in [
        // Countersunk at both ends.
        "part = box(40,30,10) | cut(cyl(3,12,at=(5,4,0))) | cut(cone(5,3,2,at=(5,4,-4))) | cut(cone(3,5,2,at=(5,4,4)))",
        // Crossed by a hole of the same size.
        "part = box(40,30,30) | cut(cyl(3,40,at=(5,4,0))) | cut(cyl(3,60,axis=\"x\",at=(0,4,0)))",
        // Into a wide cavity that is open at the side.
        "part = box(40,30,30) | cut(cyl(3,40,at=(5,4,0))) | cut(box(60,20,8,at=(0,0,0)))",
        // Few facets.
        "part = box(40,30,10) | cut(cyl(3,12,at=(5,4,0),segs=16))",
    ] {
        let r = check_bores(&stl_part(script), r#"{"id": "h", "center_mm": [5, 4], "diameter_mm": 6, "diameter_tol_mm": 0.2, "kind": "through"}"#);
        assert!(r.passed, "{script}: {:?}", r.features);
    }
}
