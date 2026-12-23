use sculta_cad::step_import::{import_step_bytes, inspect_step_bytes};
use sculta_core::invariants::MeshInvariants;
use sculta_core::scene::Scene;
use sculta_lang::{eval_script, Dialect};
use std::time::Instant;

#[test]
fn issue_866_brep_with_voids_keeps_cavity_and_summary_counts() {
    let mut scene = Scene::new();
    eval_script(
        &mut scene,
        Dialect::Pipe,
        "units(\"mm\")\n_c = box(4,4,4)\nb = box(10,10,10) | cut(_c)",
    )
    .expect("eval hollow box");
    let step = scene.export_scene_bytes("step").expect("export STEP");
    let summary = inspect_step_bytes(&step).expect("inspect STEP");
    assert_eq!(summary.solids.len(), 1);
    assert_eq!(
        summary.solids[0].face_count, 12,
        "BREP_WITH_VOIDS summary must include both outer (6) and void (6) faces"
    );

    let imported = import_step_bytes(&step).expect("import STEP");
    assert!(
        imported.is_watertight(),
        "skipped={:?} open={:?}",
        imported.skipped_faces,
        imported.open_parts
    );
    let name = imported
        .scene
        .part_names()
        .into_iter()
        .next()
        .expect("one part");
    let part = imported.scene.get_part(&name).expect("part");
    assert!(MeshInvariants::compute(part).is_valid_solid());
    let volume = part.signed_volume();
    assert!(
        (volume - 936.0).abs() < 0.01,
        "expected hollow cavity volume 936 mm^3, got {volume}"
    );
}

#[test]
fn issue_867_trimmed_bspline_import_is_deterministic() {
    // Domed degree-2 B-spline surface trimmed to a square boundary with interior Steiner points
    // that trigger multiple Lawson edge-flip passes.
    let step = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Domed BSpline'),'2;1');
FILE_NAME('dome.step','2026-12-23T00:00:00',('Author'),(''),'sculta','sculta','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));
ENDSEC;
DATA;
#1 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#10 = MANIFOLD_SOLID_BREP('DomePatch',#11);
#11 = CLOSED_SHELL('',(#20));
#20 = ADVANCED_FACE('',(#21),#30,.T.);
#21 = FACE_OUTER_BOUND('',#22,.T.);
#22 = EDGE_LOOP('',(#40,#41,#42,#43));

#30 = B_SPLINE_SURFACE_WITH_KNOTS('',2,2,(
  (#100,#101,#102),
  (#103,#104,#105),
  (#106,#107,#108)
),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.);
#100 = CARTESIAN_POINT('',(0.,0.,0.));
#101 = CARTESIAN_POINT('',(0.,5.,2.));
#102 = CARTESIAN_POINT('',(0.,10.,0.));
#103 = CARTESIAN_POINT('',(5.,0.,2.));
#104 = CARTESIAN_POINT('',(5.,5.,6.));
#105 = CARTESIAN_POINT('',(5.,10.,2.));
#106 = CARTESIAN_POINT('',(10.,0.,0.));
#107 = CARTESIAN_POINT('',(10.,5.,2.));
#108 = CARTESIAN_POINT('',(10.,10.,0.));

#50 = VERTEX_POINT('',#100);
#51 = VERTEX_POINT('',#106);
#52 = VERTEX_POINT('',#108);
#53 = VERTEX_POINT('',#102);

#60 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#100,#103,#106),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#61 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#106,#107,#108),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#62 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#108,#105,#102),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#63 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#102,#101,#100),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);

#70 = EDGE_CURVE('',#50,#51,#60,.T.);
#71 = EDGE_CURVE('',#51,#52,#61,.T.);
#72 = EDGE_CURVE('',#52,#53,#62,.T.);
#73 = EDGE_CURVE('',#53,#50,#63,.T.);

#40 = ORIENTED_EDGE('',*,*,#70,.T.);
#41 = ORIENTED_EDGE('',*,*,#71,.T.);
#42 = ORIENTED_EDGE('',*,*,#72,.T.);
#43 = ORIENTED_EDGE('',*,*,#73,.T.);
ENDSEC;
END-ISO-10303-21;
"#;

    let first = import_step_bytes(step.as_bytes()).expect("first import");
    let base_mesh = first.scene.get_part("DomePatch").expect("DomePatch");
    assert!(base_mesh.faces.len() > 20, "expected interior tessellation");
    let base_verts: Vec<[u64; 3]> = base_mesh
        .verts
        .iter()
        .map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()])
        .collect();
    let base_faces: Vec<Vec<usize>> = base_mesh
        .faces
        .iter()
        .map(|f| f.verts.to_vec())
        .collect();

    for run in 1..10 {
        let rep = import_step_bytes(step.as_bytes()).expect("repeat import");
        let mesh = rep.scene.get_part("DomePatch").expect("DomePatch");
        let verts: Vec<[u64; 3]> = mesh
            .verts
            .iter()
            .map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()])
            .collect();
        let faces: Vec<Vec<usize>> = mesh.faces.iter().map(|f| f.verts.to_vec()).collect();
        assert_eq!(verts, base_verts, "vertices differed on run {run}");
        assert_eq!(faces, base_faces, "face triangulation differed on run {run}");
    }
}

/// Realistic OCCT/build123d STEP AP214 for `Box(40, 30, 6) - Pos(hx, hy, 0) * Cylinder(r, 10)`.
fn occt_plate_with_offset_through_hole_step(hx: f64, hy: f64, r: f64) -> String {
    let sx = hx + r;
    let sy = hy;
    format!(
        r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Open CASCADE Model'),'2;1');
FILE_NAME('plate.step','2026-12-23T00:00:00',('Author'),(''),'Open CASCADE STEP processor 8.0','build123d','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));
ENDSEC;
DATA;
#1 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#10 = MANIFOLD_SOLID_BREP('PlateWithHole',#11);
#11 = CLOSED_SHELL('',(#100,#110,#120,#130,#140,#150,#200));

#20 = DIRECTION('',(1.,0.,0.));
#21 = DIRECTION('',(-1.,0.,0.));
#22 = DIRECTION('',(0.,1.,0.));
#23 = DIRECTION('',(0.,-1.,0.));
#24 = DIRECTION('',(0.,0.,1.));
#25 = DIRECTION('',(0.,0.,-1.));

#30 = CARTESIAN_POINT('',(-20.,-15.,-3.));
#31 = CARTESIAN_POINT('',( 20.,-15.,-3.));
#32 = CARTESIAN_POINT('',( 20., 15.,-3.));
#33 = CARTESIAN_POINT('',(-20., 15.,-3.));
#34 = CARTESIAN_POINT('',(-20.,-15., 3.));
#35 = CARTESIAN_POINT('',( 20.,-15., 3.));
#36 = CARTESIAN_POINT('',( 20., 15., 3.));
#37 = CARTESIAN_POINT('',(-20., 15., 3.));

#40 = VERTEX_POINT('',#30);
#41 = VERTEX_POINT('',#31);
#42 = VERTEX_POINT('',#32);
#43 = VERTEX_POINT('',#33);
#44 = VERTEX_POINT('',#34);
#45 = VERTEX_POINT('',#35);
#46 = VERTEX_POINT('',#36);
#47 = VERTEX_POINT('',#37);

#50 = VECTOR('',#20,1.);
#51 = VECTOR('',#22,1.);
#52 = VECTOR('',#24,1.);
#53 = LINE('',#30,#50);
#54 = LINE('',#31,#51);
#55 = LINE('',#33,#50);
#56 = LINE('',#30,#51);
#57 = LINE('',#34,#50);
#58 = LINE('',#35,#51);
#59 = LINE('',#37,#50);
#60 = LINE('',#34,#51);
#61 = LINE('',#30,#52);
#62 = LINE('',#31,#52);
#63 = LINE('',#32,#52);
#64 = LINE('',#33,#52);

#70 = EDGE_CURVE('',#40,#41,#53,.T.);
#71 = EDGE_CURVE('',#41,#42,#54,.T.);
#72 = EDGE_CURVE('',#42,#43,#55,.F.);
#73 = EDGE_CURVE('',#43,#40,#56,.F.);
#74 = EDGE_CURVE('',#44,#45,#57,.T.);
#75 = EDGE_CURVE('',#45,#46,#58,.T.);
#76 = EDGE_CURVE('',#46,#47,#59,.F.);
#77 = EDGE_CURVE('',#47,#44,#60,.F.);
#78 = EDGE_CURVE('',#40,#44,#61,.T.);
#79 = EDGE_CURVE('',#41,#45,#62,.T.);
#80 = EDGE_CURVE('',#42,#46,#63,.T.);
#81 = EDGE_CURVE('',#43,#47,#64,.T.);

/* Front (-Y) */
#100 = ADVANCED_FACE('',(#101),#102,.T.);
#101 = FACE_OUTER_BOUND('',#103,.T.);
#102 = PLANE('',#104);
#104 = AXIS2_PLACEMENT_3D('',#30,#23,#20);
#103 = EDGE_LOOP('',(#105,#106,#107,#108));
#105 = ORIENTED_EDGE('',*,*,#70,.T.);
#106 = ORIENTED_EDGE('',*,*,#79,.T.);
#107 = ORIENTED_EDGE('',*,*,#74,.F.);
#108 = ORIENTED_EDGE('',*,*,#78,.F.);

/* Right (+X) */
#110 = ADVANCED_FACE('',(#111),#112,.T.);
#111 = FACE_OUTER_BOUND('',#113,.T.);
#112 = PLANE('',#114);
#114 = AXIS2_PLACEMENT_3D('',#31,#20,#22);
#113 = EDGE_LOOP('',(#115,#116,#117,#118));
#115 = ORIENTED_EDGE('',*,*,#71,.T.);
#116 = ORIENTED_EDGE('',*,*,#80,.T.);
#117 = ORIENTED_EDGE('',*,*,#75,.F.);
#118 = ORIENTED_EDGE('',*,*,#79,.F.);

/* Back (+Y) */
#120 = ADVANCED_FACE('',(#121),#122,.T.);
#121 = FACE_OUTER_BOUND('',#123,.T.);
#122 = PLANE('',#124);
#124 = AXIS2_PLACEMENT_3D('',#32,#22,#21);
#123 = EDGE_LOOP('',(#125,#126,#127,#128));
#125 = ORIENTED_EDGE('',*,*,#72,.T.);
#126 = ORIENTED_EDGE('',*,*,#81,.T.);
#127 = ORIENTED_EDGE('',*,*,#76,.F.);
#128 = ORIENTED_EDGE('',*,*,#80,.F.);

/* Left (-X) */
#130 = ADVANCED_FACE('',(#131),#132,.T.);
#131 = FACE_OUTER_BOUND('',#133,.T.);
#132 = PLANE('',#134);
#134 = AXIS2_PLACEMENT_3D('',#33,#21,#23);
#133 = EDGE_LOOP('',(#135,#136,#137,#138));
#135 = ORIENTED_EDGE('',*,*,#73,.T.);
#136 = ORIENTED_EDGE('',*,*,#78,.T.);
#137 = ORIENTED_EDGE('',*,*,#77,.F.);
#138 = ORIENTED_EDGE('',*,*,#81,.F.);

/* Top (+Z) with circular hole */
#140 = ADVANCED_FACE('',(#141,#142),#143,.T.);
#141 = FACE_OUTER_BOUND('',#144,.T.);
#142 = FACE_BOUND('',#145,.T.);
#143 = PLANE('',#146);
#146 = AXIS2_PLACEMENT_3D('',#34,#24,#20);
#144 = EDGE_LOOP('',(#147,#148,#149,#1491));
#147 = ORIENTED_EDGE('',*,*,#74,.T.);
#148 = ORIENTED_EDGE('',*,*,#75,.T.);
#149 = ORIENTED_EDGE('',*,*,#76,.T.);
#1491 = ORIENTED_EDGE('',*,*,#77,.T.);
#145 = EDGE_LOOP('',(#1492));
#1492 = ORIENTED_EDGE('',*,*,#220,.F.);

/* Bottom (-Z) with circular hole */
#150 = ADVANCED_FACE('',(#151,#152),#153,.T.);
#151 = FACE_OUTER_BOUND('',#154,.T.);
#152 = FACE_BOUND('',#155,.T.);
#153 = PLANE('',#156);
#156 = AXIS2_PLACEMENT_3D('',#30,#25,#20);
#154 = EDGE_LOOP('',(#157,#158,#159,#1591));
#157 = ORIENTED_EDGE('',*,*,#73,.F.);
#158 = ORIENTED_EDGE('',*,*,#72,.F.);
#159 = ORIENTED_EDGE('',*,*,#71,.F.);
#1591 = ORIENTED_EDGE('',*,*,#70,.F.);
#155 = EDGE_LOOP('',(#1592));
#1592 = ORIENTED_EDGE('',*,*,#221,.T.);

/* Cylindrical bore wall at (hx, hy) radius r, inward (same_sense = .F.) */
#200 = ADVANCED_FACE('',(#201),#202,.F.);
#201 = FACE_BOUND('',#203,.T.);
#202 = CYLINDRICAL_SURFACE('',#204,{r:.6});
#204 = AXIS2_PLACEMENT_3D('',#205,#24,#20);
#205 = CARTESIAN_POINT('',({hx:.6},{hy:.6},-3.));
#206 = CARTESIAN_POINT('',({hx:.6},{hy:.6}, 3.));
#207 = CARTESIAN_POINT('',({sx:.6},{sy:.6},-3.));
#208 = CARTESIAN_POINT('',({sx:.6},{sy:.6}, 3.));
#209 = VERTEX_POINT('',#207);
#210 = VERTEX_POINT('',#208);

#203 = EDGE_LOOP('',(#211,#212,#213,#214));
#211 = ORIENTED_EDGE('',*,*,#215,.T.);
#212 = ORIENTED_EDGE('',*,*,#220,.T.);
#213 = ORIENTED_EDGE('',*,*,#215,.F.);
#214 = ORIENTED_EDGE('',*,*,#221,.F.);

#215 = EDGE_CURVE('',#209,#210,#216,.T.);
#216 = SEAM_CURVE('',#217,(#218,#218),.PCURVE_S1.);
#217 = LINE('',#207,#52);
#218 = PCURVE('',#202,#219);
#219 = DEFINITIONAL_REPRESENTATION('',(),#2191);
#2191 = GEOMETRIC_REPRESENTATION_CONTEXT(2);

#220 = EDGE_CURVE('',#210,#210,#222,.T.);
#222 = SURFACE_CURVE('',#223,(#218),.PCURVE_S1.);
#223 = CIRCLE('',#224,{r:.6});
#224 = AXIS2_PLACEMENT_3D('',#206,#24,#20);

#221 = EDGE_CURVE('',#209,#209,#225,.T.);
#225 = SURFACE_CURVE('',#226,(#218),.PCURVE_S1.);
#226 = CIRCLE('',#204,{r:.6});
ENDSEC;
END-ISO-10303-21;
"#
    )
}

#[test]
fn issue_874_off_center_through_hole_imports_watertight() {
    for (hx, hy, r) in [(0.0, 0.0, 3.0), (5.0, 4.0, 3.0), (-8.0, -6.0, 3.0), (12.0, -9.0, 2.5)] {
        let step = occt_plate_with_offset_through_hole_step(hx, hy, r);
        let imported = import_step_bytes(step.as_bytes()).expect("import plate");
        assert!(
            imported.is_watertight(),
            "offset ({hx}, {hy}) r={r} failed strict watertightness: skipped={:?} open={:?}",
            imported.skipped_faces,
            imported.open_parts
        );
        let mesh = imported.scene.get_part("PlateWithHole").expect("part");
        let inv = MeshInvariants::compute(mesh);
        assert!(
            inv.is_valid_solid(),
            "offset ({hx}, {hy}) r={r} invalid solid: {inv:?}"
        );
        let expected_vol = 40.0 * 30.0 * 6.0 - std::f64::consts::PI * r * r * 6.0;
        let got_vol = mesh.signed_volume();
        assert!(
            (got_vol - expected_vol).abs() < 15.0,
            "offset ({hx}, {hy}) r={r}: expected ~{expected_vol:.2} mm^3, got {got_vol:.2}"
        );
    }
}

#[test]
fn issue_878_surface_of_linear_extrusion_bezier_imports_watertight() {
    // Exact build123d / OCCT geometry from #878:
    // Wire([Edge.make_bezier((0, 0), (5, 8), (10, 0)), Edge.make_line((10, 0), (0, 0))])
    // extruded by amount=3 along +Z -> 10 x 4 x 3 mm solid with volume -> 80 mm^3.
    let step = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Open CASCADE Model'),'2;1');
FILE_NAME('curve.step','2026-12-23T00:00:00',('Author'),(''),'Open CASCADE STEP processor 8.0','build123d','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));
ENDSEC;
DATA;
#1 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#10 = MANIFOLD_SOLID_BREP('ExtrudedBezier',#11);
#11 = CLOSED_SHELL('',(#100,#110,#120,#130));

#20 = DIRECTION('',(1.,0.,0.));
#21 = DIRECTION('',(0.,1.,0.));
#22 = DIRECTION('',(0.,0.,1.));
#23 = DIRECTION('',(0.,0.,-1.));
#24 = DIRECTION('',(0.,-1.,0.));

#30 = CARTESIAN_POINT('',(0.,0.,0.));
#31 = CARTESIAN_POINT('',(5.,8.,0.));
#32 = CARTESIAN_POINT('',(10.,0.,0.));
#33 = CARTESIAN_POINT('',(0.,0.,3.));
#34 = CARTESIAN_POINT('',(5.,8.,3.));
#35 = CARTESIAN_POINT('',(10.,0.,3.));

#40 = VERTEX_POINT('',#30);
#41 = VERTEX_POINT('',#32);
#42 = VERTEX_POINT('',#33);
#43 = VERTEX_POINT('',#35);

#50 = VECTOR('',#22,1.);
#51 = VECTOR('',#20,1.);

/* Bottom and top quadratic Bezier curves */
#60 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#30,#31,#32),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);
#61 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#33,#34,#35),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);
/* Straight baseline and vertical ruling lines */
#62 = LINE('',#32,#51);
#63 = LINE('',#35,#51);
#64 = LINE('',#30,#50);
#65 = LINE('',#32,#50);

#70 = EDGE_CURVE('',#40,#41,#60,.T.); /* bottom bezier: (0,0,0) -> (10,0,0) */
#71 = EDGE_CURVE('',#41,#40,#62,.F.); /* bottom line:   (10,0,0) -> (0,0,0) */
#72 = EDGE_CURVE('',#42,#43,#61,.T.); /* top bezier:    (0,0,3) -> (10,0,3) */
#73 = EDGE_CURVE('',#43,#42,#63,.F.); /* top line:      (10,0,3) -> (0,0,3) */
#74 = EDGE_CURVE('',#40,#42,#64,.T.); /* vertical at x=0: (0,0,0) -> (0,0,3) */
#75 = EDGE_CURVE('',#41,#43,#65,.T.); /* vertical at x=10: (10,0,0) -> (10,0,3) */

/* Bottom cap (-Z): CCW from -Z is (0,0,0) -> Bezier -> (10,0,0) -> Line -> (0,0,0) */
#100 = ADVANCED_FACE('',(#101),#102,.T.);
#101 = FACE_OUTER_BOUND('',#103,.T.);
#102 = PLANE('',#104);
#104 = AXIS2_PLACEMENT_3D('',#30,#23,#20);
#103 = EDGE_LOOP('',(#105,#106));
#105 = ORIENTED_EDGE('',*,*,#70,.T.);
#106 = ORIENTED_EDGE('',*,*,#71,.T.);

/* Top cap (+Z): CCW from +Z is (0,0,3) -> Line rev -> (10,0,3) -> Bezier rev -> (0,0,3) */
#110 = ADVANCED_FACE('',(#111),#112,.T.);
#111 = FACE_OUTER_BOUND('',#113,.T.);
#112 = PLANE('',#114);
#114 = AXIS2_PLACEMENT_3D('',#33,#22,#20);
#113 = EDGE_LOOP('',(#115,#116));
#115 = ORIENTED_EDGE('',*,*,#73,.F.);
#116 = ORIENTED_EDGE('',*,*,#72,.F.);

/* Flat front wall (-Y): (0,0,0) -> (10,0,0) -> (10,0,3) -> (0,0,3) */
#120 = ADVANCED_FACE('',(#121),#122,.T.);
#121 = FACE_OUTER_BOUND('',#123,.T.);
#122 = PLANE('',#124);
#124 = AXIS2_PLACEMENT_3D('',#30,#24,#20);
#123 = EDGE_LOOP('',(#125,#126,#127,#128));
#125 = ORIENTED_EDGE('',*,*,#71,.F.);
#126 = ORIENTED_EDGE('',*,*,#75,.T.);
#127 = ORIENTED_EDGE('',*,*,#73,.T.);
#128 = ORIENTED_EDGE('',*,*,#74,.F.);

/* Curved extruded Bezier wall: SURFACE_OF_LINEAR_EXTRUSION */
#130 = ADVANCED_FACE('',(#131),#132,.T.);
#131 = FACE_OUTER_BOUND('',#133,.T.);
#132 = SURFACE_OF_LINEAR_EXTRUSION('',#60,#50);
#133 = EDGE_LOOP('',(#134,#135,#136,#137));
#134 = ORIENTED_EDGE('',*,*,#70,.F.); /* (10,0,0) -> Bezier -> (0,0,0) */
#135 = ORIENTED_EDGE('',*,*,#74,.T.); /* (0,0,0) -> (0,0,3) */
#136 = ORIENTED_EDGE('',*,*,#72,.T.); /* (0,0,3) -> Bezier -> (10,0,3) */
#137 = ORIENTED_EDGE('',*,*,#75,.F.); /* (10,0,3) -> (10,0,0) */
ENDSEC;
END-ISO-10303-21;
"#;

    let imported = import_step_bytes(step.as_bytes()).expect("import linear extrusion");
    assert!(
        imported.is_watertight(),
        "SURFACE_OF_LINEAR_EXTRUSION failed strict import: skipped={:?} open={:?}",
        imported.skipped_faces,
        imported.open_parts
    );
    let mesh = imported
        .scene
        .get_part("ExtrudedBezier")
        .expect("ExtrudedBezier");
    let inv = MeshInvariants::compute(mesh);
    assert!(inv.is_valid_solid(), "invalid solid: {inv:?}");
    let sz = mesh.aabb().size();
    assert!((sz.x - 10.0).abs() < 1e-3, "expected size_x=10, got {}", sz.x);
    assert!((sz.y - 4.0).abs() < 1e-2, "expected size_y=4, got {}", sz.y);
    assert!((sz.z - 3.0).abs() < 1e-3, "expected size_z=3, got {}", sz.z);
    let vol = mesh.signed_volume();
    assert!(
        (vol - 80.0).abs() < 0.6,
        "expected volume approaching 80 mm^3, got {vol:.4}"
    );

    // The same solid through a reversed shell. Import turns an inside-out part the right way
    // round, so what shows a face turned twice, or not at all, is a part that is no longer solid.
    let reversed = step.replace(
        "MANIFOLD_SOLID_BREP('ExtrudedBezier',#11);",
        "MANIFOLD_SOLID_BREP('ExtrudedBezier',#12);\n#12 = ORIENTED_CLOSED_SHELL('',*,#11,.F.);",
    );
    let imported = import_step_bytes(reversed.as_bytes()).expect("import reversed shell");
    let mesh = imported.scene.get_part("ExtrudedBezier").expect("reversed part");
    let inv = MeshInvariants::compute(mesh);
    assert!(inv.is_valid_solid(), "faces of a reversed shell disagree: {inv:?}");
}

#[test]
fn issue_906_color_fanout_dag_completes_instantly() {
    // Layered reference DAG from #906: W=12 entities across 8 layers -> 12^8 = 430M paths
    // without memoization/visited tracking.
    let w = 12usize;
    let layers = 8usize;
    let mut step = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('DAG'),'2;1');\nFILE_NAME('dag.step','','','','','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n",
    );
    let layer0_refs: Vec<String> = (0..w).map(|j| format!("#{}", 100 + j)).collect();
    step.push_str(&format!(
        "#1 = PRESENTATION_STYLE_ASSIGNMENT(({}));\n#2 = STYLED_ITEM('',(#1),#3);\n",
        layer0_refs.join(",")
    ));
    for l in 0..layers {
        let next_refs: Vec<String> = if l + 1 < layers {
            (0..w)
                .map(|j| format!("#{}", 100 + (l + 1) * w + j))
                .collect()
        } else {
            Vec::new()
        };
        let args = next_refs.join(",");
        for j in 0..w {
            let id = 100 + l * w + j;
            step.push_str(&format!("#{id} = SURFACE_STYLE_USAGE(.BOTH.,({args}));\n"));
        }
    }
    step.push_str("ENDSEC;\nEND-ISO-10303-21;\n");

    let start = Instant::now();
    let summary = inspect_step_bytes(step.as_bytes()).expect("inspect DAG");
    let elapsed = start.elapsed();
    assert!(
        elapsed.as_millis() < 500,
        "inspect_step_bytes took {:?} on W=12 8-layer color DAG (expected < 500 ms)",
        elapsed
    );
    assert!(summary.colors.is_empty());
}
