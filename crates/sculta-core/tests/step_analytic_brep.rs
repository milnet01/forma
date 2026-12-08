//! Pure-Rust ISO 10303-21 (STEP AP214) B-Rep topology + geometry verifier and integration tests
//! for polyhedral-witnessed analytic STEP lifting (`step_brep.rs`).

use sculta_core::analytic::AnalyticSurface;
use sculta_core::boolean::{boolean_batch, boolean_op, BoolOp};
use sculta_core::export::{write_scene_step_bytes_with_unit, write_step_bytes, write_step_bytes_with_unit};
use sculta_core::math::Vec3;
use sculta_core::mesh::Material;
use sculta_core::ops::{array_radial, bevel_edges, mirror_mesh, shell_solid, subsurf_catmull_clark};
use sculta_core::primitives::{
    make_arc_tube, make_box, make_cone, make_cylinder, make_gear, make_pipe, make_revolve,
    make_sphere, make_torus, make_tube,
};
use sculta_core::selector::EdgeSelector;
use sculta_core::Unit;
use std::collections::HashMap;

#[derive(Debug, Clone)]
enum StepEntity {
    CartesianPoint(Vec3),
    Direction(Vec3),
    Vector(usize),
    Axis2(usize, usize, usize),
    VertexPoint(usize),
    Line(usize, usize),
    Circle(usize, f64),
    Ellipse(usize, f64, f64),
    BSplineCurve {
        degree: usize,
        ctrl_pts: Vec<usize>,
        mults: Vec<usize>,
    },
    Plane(usize),
    CylindricalSurface(usize, f64),
    ConicalSurface(usize, f64, f64),
    SphericalSurface(usize, f64),
    ToroidalSurface(usize, f64, f64),
    EdgeCurve(usize, usize, usize, bool),
    OrientedEdge(usize, bool),
    EdgeLoop(Vec<usize>),
    VertexLoop(usize),
    FaceBound {
        loop_id: usize,
        orientation: bool,
    },
    AdvancedFace {
        bounds: Vec<usize>,
        surf_id: usize,
        same_sense: bool,
    },
    ClosedShell(Vec<usize>),
    ManifoldSolidBrep {
        name: String,
        shell_id: usize,
    },
    Other,
}

#[derive(Debug, Default)]
struct StepStats {
    solids: usize,
    faces: usize,
    planes: usize,
    cylinders: Vec<(f64, bool)>,
    cones: Vec<(f64, f64, bool)>,
    spheres: Vec<(f64, bool)>,
    tori: Vec<(f64, f64, bool)>,
    lines: usize,
    circles: Vec<f64>,
    ellipses: Vec<(f64, f64)>,
    bsplines: usize,
    vertex_loops: usize,
    max_vertex_curve_err: f64,
    max_curve_surface_err: f64,
}

fn parse_ref(s: &str) -> usize {
    s.trim()
        .strip_prefix('#')
        .unwrap_or_else(|| panic!("expected #id ref, got {s:?}"))
        .parse()
        .unwrap_or_else(|e| panic!("bad #id {s:?}: {e}"))
}

fn parse_f64(s: &str) -> f64 {
    s.trim()
        .parse::<f64>()
        .unwrap_or_else(|e| panic!("bad f64 {s:?}: {e}"))
}

fn parse_bool(s: &str) -> bool {
    match s.trim() {
        ".T." => true,
        ".F." => false,
        other => panic!("expected .T./.F., got {other:?}"),
    }
}

fn split_top_level(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '\'' => in_str = !in_str,
            '(' if !in_str => depth += 1,
            ')' if !in_str => depth -= 1,
            ',' if !in_str && depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn strip_parens(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or_else(|| panic!("expected (...), got {t:?}"))
}

fn parse_vec3_tuple(s: &str) -> Vec3 {
    let parts = split_top_level(strip_parens(s));
    assert_eq!(parts.len(), 3, "bad 3-tuple: {s:?}");
    let v = Vec3::new(parse_f64(parts[0]), parse_f64(parts[1]), parse_f64(parts[2]));
    assert!(v.is_finite(), "non-finite STEP vector: {s:?}");
    v
}

fn parse_ref_list(s: &str) -> Vec<usize> {
    let inner = strip_parens(s).trim();
    if inner.is_empty() {
        return Vec::new();
    }
    split_top_level(inner).into_iter().map(parse_ref).collect()
}

fn parse_step_entities(step: &str) -> HashMap<usize, StepEntity> {
    let mut map = HashMap::new();
    let mut in_data = false;
    for raw_line in step.lines() {
        let line = raw_line.trim();
        if line == "DATA;" {
            in_data = true;
            continue;
        }
        if line == "ENDSEC;" {
            in_data = false;
            continue;
        }
        if !in_data || !line.starts_with('#') {
            continue;
        }
        let line = line.strip_suffix(';').expect("STEP line must end with ';'");
        let (id_str, rhs) = line.split_once('=').expect("STEP line must have '='");
        let id = parse_ref(id_str);
        assert!(!map.contains_key(&id), "duplicate STEP entity #{id}");

        let entity = if rhs.starts_with('(') {
            StepEntity::Other
        } else {
            let (kw, rest) = rhs.split_once('(').expect("entity must have '('");
            let body = rest.strip_suffix(')').expect("entity must end with ')'");
            let args = split_top_level(body);
            match kw {
                "CARTESIAN_POINT" => StepEntity::CartesianPoint(parse_vec3_tuple(args[1])),
                "DIRECTION" => {
                    let d = parse_vec3_tuple(args[1]);
                    assert!((d.len() - 1.0).abs() < 1e-5, "non-unit DIRECTION #{id}: {d:?}");
                    StepEntity::Direction(d)
                }
                "VECTOR" => StepEntity::Vector(parse_ref(args[1])),
                "AXIS2_PLACEMENT_3D" => {
                    StepEntity::Axis2(parse_ref(args[1]), parse_ref(args[2]), parse_ref(args[3]))
                }
                "VERTEX_POINT" => StepEntity::VertexPoint(parse_ref(args[1])),
                "LINE" => StepEntity::Line(parse_ref(args[1]), parse_ref(args[2])),
                "CIRCLE" => StepEntity::Circle(parse_ref(args[1]), parse_f64(args[2])),
                "ELLIPSE" => {
                    let a = parse_f64(args[2]);
                    let b = parse_f64(args[3]);
                    assert!(a >= b - 1e-12 && b > 0.0, "invalid ELLIPSE #{id}: a={a} b={b}");
                    StepEntity::Ellipse(parse_ref(args[1]), a, b)
                }
                "B_SPLINE_CURVE_WITH_KNOTS" => {
                    let degree: usize = args[1].parse().expect("valid bspline degree");
                    let ctrl_pts = parse_ref_list(args[2]);
                    let _closed = parse_bool(args[4]);
                    let mults: Vec<usize> = split_top_level(strip_parens(args[6]))
                        .into_iter()
                        .map(|x| x.parse::<usize>().expect("valid knot multiplicity"))
                        .collect();
                    let knots: Vec<f64> = split_top_level(strip_parens(args[7]))
                        .into_iter()
                        .map(parse_f64)
                        .collect();
                    assert_eq!(mults.len(), knots.len(), "BSpline #{id} mult/knot len mismatch");
                    let mult_sum: usize = mults.iter().sum();
                    assert_eq!(
                        mult_sum,
                        ctrl_pts.len() + degree + 1,
                        "BSpline #{id} knot sum {mult_sum} != ctrl {} + deg {degree} + 1",
                        ctrl_pts.len()
                    );
                    for k in knots.windows(2) {
                        assert!(k[1] > k[0], "BSpline #{id} knots not strictly increasing");
                    }
                    StepEntity::BSplineCurve {
                        degree,
                        ctrl_pts,
                        mults,
                    }
                }
                "PLANE" => StepEntity::Plane(parse_ref(args[1])),
                "CYLINDRICAL_SURFACE" => {
                    StepEntity::CylindricalSurface(parse_ref(args[1]), parse_f64(args[2]))
                }
                "CONICAL_SURFACE" => {
                    StepEntity::ConicalSurface(parse_ref(args[1]), parse_f64(args[2]), parse_f64(args[3]))
                }
                "SPHERICAL_SURFACE" => {
                    StepEntity::SphericalSurface(parse_ref(args[1]), parse_f64(args[2]))
                }
                "TOROIDAL_SURFACE" => {
                    StepEntity::ToroidalSurface(parse_ref(args[1]), parse_f64(args[2]), parse_f64(args[3]))
                }
                "EDGE_CURVE" => StepEntity::EdgeCurve(
                    parse_ref(args[1]),
                    parse_ref(args[2]),
                    parse_ref(args[3]),
                    parse_bool(args[4]),
                ),
                "ORIENTED_EDGE" => StepEntity::OrientedEdge(parse_ref(args[3]), parse_bool(args[4])),
                "EDGE_LOOP" => StepEntity::EdgeLoop(parse_ref_list(args[1])),
                "VERTEX_LOOP" => StepEntity::VertexLoop(parse_ref(args[1])),
                "FACE_OUTER_BOUND" | "FACE_BOUND" => StepEntity::FaceBound {
                    loop_id: parse_ref(args[1]),
                    orientation: parse_bool(args[2]),
                },
                "ADVANCED_FACE" => StepEntity::AdvancedFace {
                    bounds: parse_ref_list(args[1]),
                    surf_id: parse_ref(args[2]),
                    same_sense: parse_bool(args[3]),
                },
                "CLOSED_SHELL" => StepEntity::ClosedShell(parse_ref_list(args[1])),
                "MANIFOLD_SOLID_BREP" => StepEntity::ManifoldSolidBrep {
                    name: args[0].trim_matches('\'').to_string(),
                    shell_id: parse_ref(args[1]),
                },
                _ => StepEntity::Other,
            }
        };
        map.insert(id, entity);
    }
    map
}

fn get_point(ents: &HashMap<usize, StepEntity>, id: usize) -> Vec3 {
    match ents.get(&id) {
        Some(StepEntity::CartesianPoint(p)) => *p,
        other => panic!("expected CARTESIAN_POINT #{id}, got {other:?}"),
    }
}

fn get_dir(ents: &HashMap<usize, StepEntity>, id: usize) -> Vec3 {
    match ents.get(&id) {
        Some(StepEntity::Direction(d)) => *d,
        other => panic!("expected DIRECTION #{id}, got {other:?}"),
    }
}

fn get_axis2(ents: &HashMap<usize, StepEntity>, id: usize) -> (Vec3, Vec3, Vec3) {
    match ents.get(&id) {
        Some(&StepEntity::Axis2(p_id, a_id, r_id)) => {
            let p = get_point(ents, p_id);
            let a = get_dir(ents, a_id);
            let r = get_dir(ents, r_id);
            assert!(
                a.dot(r).abs() < 1e-5,
                "AXIS2_PLACEMENT_3D #{id} axis and ref_dir not orthogonal: dot={}",
                a.dot(r)
            );
            (p, a, r)
        }
        other => panic!("expected AXIS2_PLACEMENT_3D #{id}, got {other:?}"),
    }
}

fn get_vertex(ents: &HashMap<usize, StepEntity>, id: usize) -> Vec3 {
    match ents.get(&id) {
        Some(&StepEntity::VertexPoint(cp)) => get_point(ents, cp),
        other => panic!("expected VERTEX_POINT #{id}, got {other:?}"),
    }
}

fn eval_surface(ents: &HashMap<usize, StepEntity>, id: usize) -> AnalyticSurface {
    match ents.get(&id) {
        Some(&StepEntity::Plane(ax)) => {
            let (origin, normal, ref_dir) = get_axis2(ents, ax);
            AnalyticSurface::Plane {
                origin,
                normal,
                ref_dir,
            }
        }
        Some(&StepEntity::CylindricalSurface(ax, radius)) => {
            let (origin, axis, ref_dir) = get_axis2(ents, ax);
            AnalyticSurface::Cylinder {
                origin,
                axis,
                ref_dir,
                radius,
            }
        }
        Some(&StepEntity::ConicalSurface(ax, base_radius, semi_angle)) => {
            let (origin, axis, ref_dir) = get_axis2(ents, ax);
            AnalyticSurface::Cone {
                origin,
                axis,
                ref_dir,
                base_radius,
                semi_angle,
            }
        }
        Some(&StepEntity::SphericalSurface(ax, radius)) => {
            let (center, axis, ref_dir) = get_axis2(ents, ax);
            AnalyticSurface::Sphere {
                center,
                axis,
                ref_dir,
                radius,
            }
        }
        Some(&StepEntity::ToroidalSurface(ax, major_radius, minor_radius)) => {
            let (center, axis, ref_dir) = get_axis2(ents, ax);
            AnalyticSurface::Torus {
                center,
                axis,
                ref_dir,
                major_radius,
                minor_radius,
            }
        }
        other => panic!("expected surface #{id}, got {other:?}"),
    }
}

/// Sample points along a STEP edge curve between `p0` and `p1` and return `(samples, max_endpoint_err)`.
fn sample_edge_curve(
    ents: &HashMap<usize, StepEntity>,
    curve_id: usize,
    p0: Vec3,
    p1: Vec3,
    same_sense: bool,
) -> (Vec<Vec3>, f64) {
    match ents.get(&curve_id) {
        Some(&StepEntity::Line(orig_id, vec_id)) => {
            let o = get_point(ents, orig_id);
            let dir = match ents.get(&vec_id) {
                Some(&StepEntity::Vector(d_id)) => get_dir(ents, d_id),
                other => panic!("expected VECTOR #{vec_id}, got {other:?}"),
            };
            let dist_line = |p: Vec3| {
                let d = p - o;
                (d - dir * d.dot(dir)).len()
            };
            let end_err = dist_line(p0).max(dist_line(p1));
            let pts: Vec<Vec3> = (0..=8)
                .map(|i| p0 + (p1 - p0) * (i as f64 / 8.0))
                .collect();
            (pts, end_err)
        }
        Some(&StepEntity::Circle(ax_id, r)) => {
            let (c, z, x) = get_axis2(ents, ax_id);
            let y = z.cross(x).normalized();
            let dist_circ = |p: Vec3| {
                let d = p - c;
                let dz = d.dot(z);
                let dr = (d - z * dz).len() - r;
                dz.hypot(dr)
            };
            let end_err = dist_circ(p0).max(dist_circ(p1));
            let ang = |p: Vec3| {
                let d = p - c;
                d.dot(y).atan2(d.dot(x))
            };
            let a0 = ang(p0);
            let mut sweep = if (p0 - p1).len() < 1e-7 {
                std::f64::consts::TAU
            } else {
                let mut da = ang(p1) - a0;
                if same_sense {
                    while da <= 0.0 {
                        da += std::f64::consts::TAU;
                    }
                } else {
                    while da >= 0.0 {
                        da -= std::f64::consts::TAU;
                    }
                }
                da
            };
            if !same_sense && (p0 - p1).len() < 1e-7 {
                sweep = -std::f64::consts::TAU;
            }
            let pts: Vec<Vec3> = (0..=16)
                .map(|i| {
                    let a = a0 + sweep * (i as f64 / 16.0);
                    let (sa, ca) = a.sin_cos();
                    c + x * (r * ca) + y * (r * sa)
                })
                .collect();
            (pts, end_err)
        }
        Some(&StepEntity::Ellipse(ax_id, a, b)) => {
            let (c, z, x) = get_axis2(ents, ax_id);
            let y = z.cross(x).normalized();
            let dist_ell = |p: Vec3| {
                let d = p - c;
                let dz = d.dot(z);
                let u = d.dot(x);
                let v = d.dot(y);
                let q = (u / a).hypot(v / b);
                dz.hypot((q - 1.0).abs() * b)
            };
            let end_err = dist_ell(p0).max(dist_ell(p1));
            let ang = |p: Vec3| {
                let d = p - c;
                (d.dot(y) / b).atan2(d.dot(x) / a)
            };
            let a0 = ang(p0);
            let sweep = if (p0 - p1).len() < 1e-7 {
                std::f64::consts::TAU
            } else {
                let mut da = ang(p1) - a0;
                while da <= 0.0 {
                    da += std::f64::consts::TAU;
                }
                da
            };
            let pts: Vec<Vec3> = (0..=16)
                .map(|i| {
                    let t = a0 + sweep * (i as f64 / 16.0);
                    let (st, ct) = t.sin_cos();
                    c + x * (a * ct) + y * (b * st)
                })
                .collect();
            (pts, end_err)
        }
        Some(StepEntity::BSplineCurve {
            degree,
            ctrl_pts,
            mults,
            ..
        }) => {
            assert_eq!(*degree, 3, "verifier expects degree-3 Hermite B-spline");
            let cpts: Vec<Vec3> = ctrl_pts.iter().map(|&id| get_point(ents, id)).collect();
            let end_err = (cpts[0] - p0).len().max((cpts[cpts.len() - 1] - p1).len());
            // Piecewise cubic Bezier spans (multiplicities [4, 3, ..., 3, 4]): 3*n + 1 control pts
            let n_spans = mults.len() - 1;
            assert_eq!(cpts.len(), 3 * n_spans + 1);
            let mut pts = Vec::with_capacity(n_spans * 4 + 1);
            for s in 0..n_spans {
                let b0 = cpts[3 * s];
                let b1 = cpts[3 * s + 1];
                let b2 = cpts[3 * s + 2];
                let b3 = cpts[3 * s + 3];
                for k in 0..4 {
                    let t = k as f64 / 4.0;
                    let mt = 1.0 - t;
                    let pt = b0 * (mt * mt * mt)
                        + b1 * (3.0 * mt * mt * t)
                        + b2 * (3.0 * mt * t * t)
                        + b3 * (t * t * t);
                    pts.push(pt);
                }
            }
            pts.push(cpts[cpts.len() - 1]);
            (pts, end_err)
        }
        other => panic!("unexpected curve #{curve_id}: {other:?}"),
    }
}

/// Full BRepCheck-equivalent verification of a STEP string.
fn verify_step_brep(step: &str, max_allowed_surf_err: f64) -> StepStats {
    assert!(step.starts_with("ISO-10303-21;"));
    assert!(step.trim_end().ends_with("END-ISO-10303-21;"));
    assert!(
        !step.contains("NaN") && !step.contains("inf"),
        "STEP contains NaN/inf"
    );
    let ents = parse_step_entities(step);
    let mut stats = StepStats::default();

    // Count unique curve primitives
    for ent in ents.values() {
        match ent {
            StepEntity::Line(_, _) => stats.lines += 1,
            StepEntity::Circle(_, r) => stats.circles.push(*r),
            StepEntity::Ellipse(_, a, b) => stats.ellipses.push((*a, *b)),
            StepEntity::BSplineCurve { .. } => stats.bsplines += 1,
            StepEntity::VertexLoop(_) => stats.vertex_loops += 1,
            _ => {}
        }
    }

    for ent in ents.values() {
        let StepEntity::ManifoldSolidBrep { name, shell_id } = ent else {
            continue;
        };
        stats.solids += 1;
        let StepEntity::ClosedShell(face_ids) = ents
            .get(shell_id)
            .unwrap_or_else(|| panic!("missing CLOSED_SHELL #{shell_id}"))
        else {
            panic!("#{shell_id} is not CLOSED_SHELL");
        };
        assert!(!face_ids.is_empty(), "empty CLOSED_SHELL on solid {name}");

        let mut ec_uses: HashMap<usize, (usize, usize)> = HashMap::new();

        for &fid in face_ids {
            stats.faces += 1;
            let StepEntity::AdvancedFace {
                bounds,
                surf_id,
                same_sense,
            } = ents
                .get(&fid)
                .unwrap_or_else(|| panic!("missing ADVANCED_FACE #{fid}"))
            else {
                panic!("#{fid} is not ADVANCED_FACE");
            };
            assert!(!bounds.is_empty(), "ADVANCED_FACE #{fid} has 0 bounds");

            let surf = eval_surface(&ents, *surf_id);
            match surf {
                AnalyticSurface::Plane { .. } => stats.planes += 1,
                AnalyticSurface::Cylinder { radius, .. } => stats.cylinders.push((radius, *same_sense)),
                AnalyticSurface::Cone {
                    base_radius,
                    semi_angle,
                    ..
                } => stats.cones.push((base_radius, semi_angle, *same_sense)),
                AnalyticSurface::Sphere { radius, .. } => stats.spheres.push((radius, *same_sense)),
                AnalyticSurface::Torus {
                    major_radius,
                    minor_radius,
                    ..
                } => stats.tori.push((major_radius, minor_radius, *same_sense)),
            }

            for &bid in bounds {
                let StepEntity::FaceBound {
                    loop_id,
                    orientation,
                    ..
                } = ents
                    .get(&bid)
                    .unwrap_or_else(|| panic!("missing FACE_BOUND #{bid}"))
                else {
                    panic!("#{bid} is not FACE_BOUND");
                };
                assert!(*orientation, "FACE_BOUND #{bid} orientation must be .T.");

                match ents.get(loop_id) {
                    Some(StepEntity::VertexLoop(vp_id)) => {
                        let p = get_vertex(&ents, *vp_id);
                        let err = surf.signed_distance(p).abs();
                        stats.max_curve_surface_err = stats.max_curve_surface_err.max(err);
                    }
                    Some(StepEntity::EdgeLoop(oe_ids)) => {
                        assert!(!oe_ids.is_empty(), "empty EDGE_LOOP #{loop_id}");
                        let mut chain_verts: Vec<(usize, usize)> = Vec::with_capacity(oe_ids.len());
                        for &oe_id in oe_ids {
                            let StepEntity::OrientedEdge(ec_id, oe_ss) = ents
                                .get(&oe_id)
                                .unwrap_or_else(|| panic!("missing ORIENTED_EDGE #{oe_id}"))
                            else {
                                panic!("#{oe_id} is not ORIENTED_EDGE");
                            };
                            let entry = ec_uses.entry(*ec_id).or_insert((0, 0));
                            if *oe_ss {
                                entry.0 += 1;
                            } else {
                                entry.1 += 1;
                            }
                            let StepEntity::EdgeCurve(v0, v1, curve_id, ec_ss) = ents
                                .get(ec_id)
                                .unwrap_or_else(|| panic!("missing EDGE_CURVE #{ec_id}"))
                            else {
                                panic!("#{ec_id} is not EDGE_CURVE");
                            };
                            let (eff_start, eff_end) = if *oe_ss { (*v0, *v1) } else { (*v1, *v0) };
                            chain_verts.push((eff_start, eff_end));

                            let p0 = get_vertex(&ents, *v0);
                            let p1 = get_vertex(&ents, *v1);
                            let (samples, vc_err) = sample_edge_curve(&ents, *curve_id, p0, p1, *ec_ss);
                            stats.max_vertex_curve_err = stats.max_vertex_curve_err.max(vc_err);
                            for pt in samples {
                                let se = surf.signed_distance(pt).abs();
                                stats.max_curve_surface_err = stats.max_curve_surface_err.max(se);
                            }
                        }
                        // Verify closed vertex-to-vertex loop continuity.
                        for i in 0..chain_verts.len() {
                            let (_, end_i) = chain_verts[i];
                            let (start_next, _) = chain_verts[(i + 1) % chain_verts.len()];
                            assert_eq!(
                                end_i, start_next,
                                "broken EDGE_LOOP #{loop_id} on face #{fid} of solid {name}: {chain_verts:?}"
                            );
                        }
                    }
                    other => panic!("unexpected loop #{loop_id}: {other:?}"),
                }
            }
        }

        // Verify strict closed-manifold edge sharing: every EDGE_CURVE used exactly once .T. and once .F.
        assert!(!ec_uses.is_empty(), "solid {name} has no edges");
        for (ec_id, (t_cnt, f_cnt)) in ec_uses {
            assert_eq!(
                (t_cnt, f_cnt),
                (1, 1),
                "solid {name}: EDGE_CURVE #{ec_id} usage (.T.={t_cnt}, .F.={f_cnt}) is non-manifold"
            );
        }
    }

    assert!(stats.solids >= 1, "STEP file contained 0 MANIFOLD_SOLID_BREP solids");
    assert!(
        stats.max_vertex_curve_err <= max_allowed_surf_err,
        "vertex-on-curve error {:.3e} > {:.3e}",
        stats.max_vertex_curve_err,
        max_allowed_surf_err
    );
    assert!(
        stats.max_curve_surface_err <= max_allowed_surf_err,
        "curve-on-surface error {:.3e} > {:.3e}",
        stats.max_curve_surface_err,
        max_allowed_surf_err
    );
    stats
}

#[test]
fn flange_4_bore_lifts_to_exact_analytic_brep_step() {
    let plate = make_box(4.0, 2.0, 0.4, 1);
    let center_bore = make_cylinder(0.5, 1.0, 32, 2);
    let with_center = boolean_op(&plate, &center_bore, BoolOp::Difference, Some("center"), 3).unwrap();
    let corner_positions = [
        Vec3::new(-1.4, -0.5, 0.0),
        Vec3::new(-1.4, 0.5, 0.0),
        Vec3::new(1.4, -0.5, 0.0),
        Vec3::new(1.4, 0.5, 0.0),
    ];
    let tools: Vec<_> = corner_positions
        .iter()
        .enumerate()
        .map(|(i, &pos)| {
            let mut c = make_cylinder(0.25, 1.0, 24, 10 + i as u32);
            c.translate(pos);
            c
        })
        .collect();
    let flange = boolean_batch(&with_center, &tools, BoolOp::Difference, Some("bolt"), 20).unwrap();

    let step = String::from_utf8(write_step_bytes(&flange).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 1e-6);

    assert_eq!(stats.planes, 6, "flange must have exactly 6 PLANE faces, got {stats:?}");
    assert_eq!(stats.cylinders.len(), 5, "flange must have 5 CYLINDRICAL_SURFACE bores: {stats:?}");
    assert!(
        stats.cylinders.iter().all(|&(_, ss)| !ss),
        "all 5 drilled bores must have same_sense = .F.: {:?}",
        stats.cylinders
    );
    let mut radii: Vec<f64> = stats.cylinders.iter().map(|&(r, _)| r).collect();
    radii.sort_by(|a, b| a.total_cmp(b));
    for &r in &radii[..4] {
        assert!((r - 0.25).abs() < 1e-9, "expected bolt radius 0.25, got {r}");
    }
    assert!((radii[4] - 0.5).abs() < 1e-9, "expected center bore radius 0.5, got {}", radii[4]);
    assert_eq!(stats.circles.len(), 10, "expected 10 CIRCLE bore rims");
    assert_eq!(stats.lines, 12, "expected 12 box LINE edges");
    assert_eq!(stats.bsplines, 0);
    // Analytic STEP should be dramatically more compact than a 546-triangle faceted STEP (~120 KB).
    assert!(
        step.len() < 15_000,
        "expected compact analytic STEP (<15 KB), got {} bytes",
        step.len()
    );
}

#[test]
fn cross_drilled_pipe_tee_lifts_curved_curved_ssi_bspline() {
    let main_cyl = make_cylinder(10.0, 40.0, 32, 1);
    let mut cross_bore = make_cylinder(7.0, 50.0, 32, 2);
    cross_bore.rotate_deg(90.0, 0.0, 0.0);
    let tee = boolean_op(&main_cyl, &cross_bore, BoolOp::Difference, Some("cross"), 3).unwrap();

    let step = String::from_utf8(write_step_bytes(&tee).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 5e-5);

    assert_eq!(stats.planes, 2, "top and bottom cap planes: {stats:?}");
    assert_eq!(stats.cylinders.len(), 2, "outer R=10 and cross-bore R=7: {stats:?}");
    assert!(stats.cylinders.iter().any(|&(r, ss)| (r - 10.0).abs() < 1e-6 && ss));
    assert!(stats.cylinders.iter().any(|&(r, ss)| (r - 7.0).abs() < 1e-6 && !ss));
    assert_eq!(stats.circles.len(), 2, "top and bottom cap circles");
    assert_eq!(
        stats.bsplines, 2,
        "2 closed curved-curved cyl∩cyl intersection B-spline loops: {stats:?}"
    );
}

#[test]
fn equal_radius_orthogonal_pipe_tee_handles_tangential_saddle() {
    let c1 = make_cylinder(10.0, 40.0, 32, 1);
    let mut c2 = make_cylinder(10.0, 40.0, 32, 2);
    c2.rotate_deg(90.0, 0.0, 0.0);
    let tee = boolean_op(&c1, &c2, BoolOp::Union, Some("branch"), 3).unwrap();

    let step = String::from_utf8(write_step_bytes(&tee).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 5e-3);

    assert_eq!(stats.planes, 4, "4 circular end caps: {stats:?}");
    assert!(
        stats.cylinders.len() >= 2,
        "expected analytic cylindrical branches, got {stats:?}"
    );
    assert!(stats.cylinders.iter().all(|&(r, ss)| (r - 10.0).abs() < 1e-2 && ss));
}

#[test]
fn hex_nut_keeps_flat_hex_planes_and_lifts_only_circular_bore() {
    let hex = make_cylinder(10.0, 5.0, 6, 1);
    let bore = make_cylinder(4.0, 10.0, 32, 2);
    let nut = boolean_op(&hex, &bore, BoolOp::Difference, Some("bore"), 3).unwrap();

    let step = String::from_utf8(write_step_bytes(&nut).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 1e-6);

    assert_eq!(stats.planes, 8, "6 hex flats + top + bottom planes: {stats:?}");
    assert_eq!(stats.cylinders.len(), 1, "only the R=4 bore should be cylindrical: {stats:?}");
    assert!((stats.cylinders[0].0 - 4.0).abs() < 1e-9 && !stats.cylinders[0].1);
    assert_eq!(stats.circles.len(), 2);
    assert_eq!(stats.lines, 18);
}

#[test]
fn oblique_miter_cut_cylinder_emits_exact_ellipse() {
    let cyl = make_cylinder(5.0, 20.0, 32, 1);
    let mut cutter = make_box(30.0, 30.0, 30.0, 2);
    cutter.translate(Vec3::new(0.0, 0.0, 15.0));
    cutter.rotate_deg(30.0, 0.0, 0.0);
    let mitered = boolean_op(&cyl, &cutter, BoolOp::Difference, Some("miter"), 3).unwrap();

    let step = String::from_utf8(write_step_bytes(&mitered).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 1e-5);

    assert_eq!(stats.cylinders.len(), 1);
    assert_eq!(stats.ellipses.len(), 1, "expected exact oblique ELLIPSE: {stats:?}");
    let (a, b) = stats.ellipses[0];
    let expected_a = 5.0 / 30.0_f64.to_radians().cos();
    assert!((b - 5.0).abs() < 1e-6, "semi-minor {b} != 5.0");
    assert!((a - expected_a).abs() < 1e-5, "semi-major {a} != {expected_a}");
}

#[test]
fn cone_frustum_pipe_sphere_and_torus_all_lift_cleanly() {
    // Pointed cone -> CONICAL_SURFACE + VERTEX_LOOP apex
    let cone = make_cone(5.0, 0.0, 10.0, 32, 1);
    let s_cone = String::from_utf8(write_step_bytes(&cone).unwrap()).unwrap();
    let st_cone = verify_step_brep(&s_cone, 1e-6);
    assert_eq!(st_cone.cones.len(), 1);
    assert_eq!(st_cone.planes, 1);
    assert_eq!(st_cone.vertex_loops, 1, "pointed cone must emit VERTEX_LOOP apex");

    // Frustum -> CONICAL_SURFACE + 2 CIRCLE caps
    let frustum = make_cone(6.0, 3.0, 10.0, 32, 2);
    let s_frust = String::from_utf8(write_step_bytes(&frustum).unwrap()).unwrap();
    let st_frust = verify_step_brep(&s_frust, 1e-6);
    assert_eq!(st_frust.cones.len(), 1);
    assert_eq!(st_frust.planes, 2);
    assert_eq!(st_frust.circles.len(), 2);

    // Pipe -> outer cylinder (.T.) + inner bore (.F.) + 2 annular planes
    let pipe = make_pipe(8.0, 5.0, 20.0, 32, 3).unwrap();
    let s_pipe = String::from_utf8(write_step_bytes(&pipe).unwrap()).unwrap();
    let st_pipe = verify_step_brep(&s_pipe, 1e-6);
    assert_eq!(st_pipe.planes, 2);
    assert_eq!(st_pipe.cylinders.len(), 2);
    assert!(st_pipe.cylinders.iter().any(|&(r, ss)| (r - 8.0).abs() < 1e-9 && ss));
    assert!(st_pipe.cylinders.iter().any(|&(r, ss)| (r - 5.0).abs() < 1e-9 && !ss));

    // Complete sphere -> 2-hemisphere SPHERICAL_SURFACE
    let sph = make_sphere(7.5, 24, 16, 4);
    let s_sph = String::from_utf8(write_step_bytes(&sph).unwrap()).unwrap();
    let st_sph = verify_step_brep(&s_sph, 1e-6);
    assert_eq!(st_sph.spheres.len(), 2);
    assert!((st_sph.spheres[0].0 - 7.5).abs() < 1e-9);

    // Complete torus -> 4-patch TOROIDAL_SURFACE
    let tor = make_torus(10.0, 3.0, 32, 16, 5);
    let s_tor = String::from_utf8(write_step_bytes(&tor).unwrap()).unwrap();
    let st_tor = verify_step_brep(&s_tor, 1e-6);
    assert_eq!(st_tor.tori.len(), 4);
    assert!((st_tor.tori[0].0 - 10.0).abs() < 1e-9);
    assert!((st_tor.tori[0].1 - 3.0).abs() < 1e-9);
}

#[test]
fn revolve_stepped_shaft_lifts_to_cylinders_cones_and_planes() {
    let profile = [
        (0.0, 0.0),
        (5.0, 0.0),
        (5.0, 10.0),
        (3.0, 14.0),
        (3.0, 22.0),
        (0.0, 22.0),
    ];
    let shaft = make_revolve(&profile, 32, 1).unwrap();
    let step = String::from_utf8(write_step_bytes(&shaft).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 1e-6);

    assert_eq!(stats.planes, 2, "bottom and top planes: {stats:?}");
    assert_eq!(stats.cylinders.len(), 2, "R=5 and R=3 cylindrical segments: {stats:?}");
    assert_eq!(stats.cones.len(), 1, "tapered transition cone: {stats:?}");
    assert_eq!(stats.circles.len(), 4);
}

#[test]
fn mirror_scale_and_radial_pattern_preserve_analytic_surfaces() {
    let plate = make_box(12.0, 6.0, 1.0, 1);
    let mut bore = make_cylinder(1.0, 3.0, 24, 2);
    bore.translate(Vec3::new(3.0, 0.0, 0.0));
    let half = boolean_op(&plate, &bore, BoolOp::Difference, Some("hole"), 3).unwrap();
    let mirrored = mirror_mesh(&half, 'x', false, 4).unwrap();

    let s_mir = String::from_utf8(write_step_bytes(&mirrored).unwrap()).unwrap();
    let st_mir = verify_step_brep(&s_mir, 1e-6);
    assert_eq!(st_mir.cylinders.len(), 1);
    assert!(
        !st_mir.cylinders[0].1,
        "mirrored bore must keep same_sense = .F."
    );

    // Non-uniform axial stretch of a cylinder preserves exact radius
    let mut stretched = make_cylinder(2.0, 4.0, 32, 5);
    stretched.scale(Vec3::new(1.0, 1.0, 3.0));
    let s_str = String::from_utf8(write_step_bytes(&stretched).unwrap()).unwrap();
    let st_str = verify_step_brep(&s_str, 1e-6);
    assert_eq!(st_str.cylinders.len(), 1);
    assert!((st_str.cylinders[0].0 - 2.0).abs() < 1e-9);

    // Radial pattern of 4 cylinders around Z
    let mut pin = make_cylinder(0.8, 4.0, 24, 6);
    pin.translate(Vec3::new(5.0, 0.0, 0.0));
    let pat = array_radial(&pin, 4, false, 7).unwrap();
    let s_pat = String::from_utf8(write_step_bytes(&pat).unwrap()).unwrap();
    let st_pat = verify_step_brep(&s_pat, 1e-6);
    assert_eq!(st_pat.cylinders.len(), 4);
}

#[test]
fn mixed_analytic_and_faceted_solid_stitches_watertight() {
    // Subdivided organic pillow (untagged facets) drilled through by an exact analytic cylinder!
    let organic = subsurf_catmull_clark(&make_box(4.0, 4.0, 2.0, 1), 1, 2);
    let bore = make_cylinder(0.6, 5.0, 32, 3);
    let hybrid = boolean_op(&organic, &bore, BoolOp::Difference, Some("bore"), 4).unwrap();

    let step = String::from_utf8(write_step_bytes(&hybrid).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 1e-4);

    assert_eq!(stats.cylinders.len(), 1, "drilled bore must remain analytic CYLINDRICAL_SURFACE");
    assert!((stats.cylinders[0].0 - 0.6).abs() < 1e-8 && !stats.cylinders[0].1);
    assert!(stats.planes > 20, "organic subsurf skin stays cleanly stitched planar facets");

    // Also test analytic plate unioned with involute gear teeth
    let gear = make_gear(12, 0.5, 1.0, 20.0, 1.0, 5).unwrap();
    let boss = make_cylinder(2.0, 2.5, 24, 6);
    let combined = boolean_op(&gear, &boss, BoolOp::Union, Some("boss"), 7).unwrap();
    let s_gear = String::from_utf8(write_step_bytes(&combined).unwrap()).unwrap();
    let st_gear = verify_step_brep(&s_gear, 1e-4);
    assert!(st_gear.cylinders.iter().any(|&(r, ss)| (r - 2.0).abs() < 1e-6 && ss));
}

#[test]
fn coplanar_union_merges_planes_and_multi_solid_scene_units_work() {
    let a = make_box(10.0, 10.0, 10.0, 1);
    let mut b = make_box(10.0, 10.0, 10.0, 2);
    b.translate(Vec3::new(10.0, 0.0, 0.0));
    let merged = boolean_op(&a, &b, BoolOp::Union, Some("b"), 3).unwrap();
    let s_merged = String::from_utf8(write_step_bytes_with_unit(&merged, Unit::Millimeter).unwrap()).unwrap();
    let st_merged = verify_step_brep(&s_merged, 1e-6);
    assert_eq!(
        st_merged.planes, 6,
        "flush union of two equal boxes should merge coplanar faces to 6 PLANEs: {st_merged:?}"
    );
    assert!(s_merged.contains("SI_UNIT(.MILLI.,.METRE.)"));

    let cyl = make_cylinder(4.0, 12.0, 32, 4);
    let scene_step = String::from_utf8(
        write_scene_step_bytes_with_unit(&[("block", &merged), ("pin", &cyl)], Unit::Inch).unwrap(),
    )
    .unwrap();
    let st_scene = verify_step_brep(&scene_step, 1e-6);
    assert_eq!(st_scene.solids, 2);
    assert_eq!(st_scene.cylinders.len(), 1);
    assert!(scene_step.contains("CONVERSION_BASED_UNIT('INCH'"));
}

#[test]
fn beveled_shelled_enclosure_lifts_outer_and_inner_fillet_cylinders() {
    let b = make_box(40.0, 20.0, 10.0, 1);
    let bev = bevel_edges(&b, &EdgeSelector::Vertical, 3.0, 4, 2).unwrap();
    let enc = shell_solid(&bev, 1.5, true, 3).unwrap();

    let step = String::from_utf8(write_step_bytes_with_unit(&enc, Unit::Millimeter).unwrap()).unwrap();
    let stats = verify_step_brep(&step, 1e-5);

    assert_eq!(
        stats.cylinders.len(),
        8,
        "expected 4 outer R=3.0 + 4 inner R=1.5 fillet cylinders: {stats:?}"
    );
    let outer_cnt = stats
        .cylinders
        .iter()
        .filter(|&&(r, ss)| (r - 3.0).abs() < 1e-6 && ss)
        .count();
    let inner_cnt = stats
        .cylinders
        .iter()
        .filter(|&&(r, ss)| (r - 1.5).abs() < 1e-6 && !ss)
        .count();
    assert_eq!(outer_cnt, 4, "4 outer R=3.0 fillets: {:?}", stats.cylinders);
    assert_eq!(inner_cnt, 4, "4 inner R=1.5 cavity fillets: {:?}", stats.cylinders);
    assert_eq!(stats.planes, 11, "4 outer + 4 inner + bottom + floor + top rim planes: {stats:?}");
}

#[test]
fn shelled_cylinder_cup_and_chamfered_cylinder_cone() {
    let cyl = make_cylinder(10.0, 20.0, 32, 1);
    let cup = shell_solid(&cyl, 1.5, true, 2).unwrap();
    let s_cup = String::from_utf8(write_step_bytes_with_unit(&cup, Unit::Millimeter).unwrap()).unwrap();
    let st_cup = verify_step_brep(&s_cup, 1e-5);
    assert_eq!(st_cup.planes, 3, "bottom, inner floor, top rim planes: {st_cup:?}");
    assert_eq!(st_cup.cylinders.len(), 2, "outer R=10 and inner R=8.5 cylinders: {st_cup:?}");
    assert!(st_cup.cylinders.iter().any(|&(r, ss)| (r - 10.0).abs() < 1e-6 && ss));
    assert!(st_cup.cylinders.iter().any(|&(r, ss)| (r - 8.5).abs() < 1e-6 && !ss));

    let chamf = bevel_edges(&cyl, &EdgeSelector::TopRim, 1.5, 1, 3).unwrap();
    let s_chamf = String::from_utf8(write_step_bytes_with_unit(&chamf, Unit::Millimeter).unwrap()).unwrap();
    let st_chamf = verify_step_brep(&s_chamf, 1e-5);
    assert_eq!(st_chamf.planes, 2, "top + bottom planes: {st_chamf:?}");
    assert_eq!(st_chamf.cylinders.len(), 1, "outer cylinder wall: {st_chamf:?}");
    assert_eq!(st_chamf.cones.len(), 1, "45-deg chamfer CONICAL_SURFACE: {st_chamf:?}");
    assert!((st_chamf.cones[0].1 - std::f64::consts::FRAC_PI_4).abs() < 1e-6);
}

#[test]
fn mitered_tube_elbow_and_circular_arc_tube_lift_to_exact_conics() {
    let elbow = make_tube(
        &[
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(20.0, 0.0, 0.0),
            Vec3::new(20.0, 20.0, 0.0),
        ],
        4.0,
        24,
        false,
        1,
    )
    .unwrap();
    let s_elbow =
        String::from_utf8(write_step_bytes_with_unit(&elbow, Unit::Millimeter).unwrap()).unwrap();
    let st_elbow = verify_step_brep(&s_elbow, 1e-5);
    assert_eq!(st_elbow.planes, 2, "2 end caps: {st_elbow:?}");
    assert_eq!(st_elbow.cylinders.len(), 2, "2 cylindrical legs: {st_elbow:?}");
    assert_eq!(st_elbow.ellipses.len(), 1, "exact miter ELLIPSE joint: {st_elbow:?}");
    assert_eq!(st_elbow.bsplines, 0, "zero BSplines on mitered tube elbow: {st_elbow:?}");

    let handle = make_arc_tube(Vec3::ZERO, 15.0, 15.0, 0.0, 180.0, 3.0, 24, 24, 2).unwrap();
    let s_handle =
        String::from_utf8(write_step_bytes_with_unit(&handle, Unit::Millimeter).unwrap()).unwrap();
    let st_handle = verify_step_brep(&s_handle, 1e-5);
    assert_eq!(st_handle.planes, 2, "2 meridian end caps: {st_handle:?}");
    assert_eq!(st_handle.tori.len(), 1, "1 toroidal arc surface: {st_handle:?}");
    assert_eq!(st_handle.circles.len(), 2, "2 exact meridian CIRCLE caps: {st_handle:?}");
    assert_eq!(st_handle.bsplines, 0, "zero BSplines on circular arc_tube: {st_handle:?}");
}

#[test]
fn bevel_all_box_and_coaxial_dome_pipe_lift_cleanly() {
    let b = make_box(30.0, 20.0, 12.0, 1);
    let bev = bevel_edges(&b, &EdgeSelector::All, 2.0, 1, 2).unwrap();
    let bore = make_cylinder(4.0, 24.0, 32, 3);
    let part = boolean_op(&bev, &bore, BoolOp::Difference, Some("bore"), 4).unwrap();
    let s_bev =
        String::from_utf8(write_step_bytes_with_unit(&part, Unit::Millimeter).unwrap()).unwrap();
    let st_bev = verify_step_brep(&s_bev, 1e-5);
    assert_eq!(st_bev.planes, 26, "6 box + 12 edge chamfers + 8 corners: {st_bev:?}");
    assert_eq!(st_bev.cylinders.len(), 1, "1 bore cylinder: {st_bev:?}");
    assert_eq!(st_bev.bsplines, 0);

    let pipe_body = make_cylinder(10.0, 20.0, 32, 5);
    let mut dome = make_sphere(12.0, 32, 16, 6);
    dome.translate(Vec3::new(0.0, 0.0, 10.0));
    let combined = boolean_op(&pipe_body, &dome, BoolOp::Union, Some("dome"), 7).unwrap();
    let s_dome =
        String::from_utf8(write_step_bytes_with_unit(&combined, Unit::Millimeter).unwrap()).unwrap();
    let st_dome = verify_step_brep(&s_dome, 1e-5);
    assert_eq!(st_dome.cylinders.len(), 1);
    assert_eq!(st_dome.spheres.len(), 1);
    assert_eq!(st_dome.bsplines, 0, "coaxial cyl∩sphere must lift to exact CIRCLE: {st_dome:?}");
}

#[test]
fn ap214_colors_and_multi_part_assembly_hierarchy_emit_valid_step() {
    let mut base = make_box(40.0, 20.0, 4.0, 1);
    let m_steel = base.add_material(Material {
        name: "steel".into(),
        color: [0.55, 0.68, 0.85, 1.0],
        metallic: 0.9,
        roughness: 0.25,
        ..Default::default()
    });
    let m_red = base.add_material(Material {
        name: "red_top".into(),
        color: [0.85, 0.20, 0.20, 1.0],
        ..Default::default()
    });
    for f in &mut base.faces {
        f.mat_id = if f.tags.iter().any(|t| t == "top") {
            m_red
        } else {
            m_steel
        };
    }

    let mut pin = make_cylinder(4.0, 12.0, 32, 2);
    let m_brass = pin.add_material(Material {
        name: "brass".into(),
        color: [0.86, 0.67, 0.25, 1.0],
        metallic: 0.9,
        roughness: 0.25,
        ..Default::default()
    });
    for f in &mut pin.faces {
        f.mat_id = m_brass;
    }

    let asm_step = String::from_utf8(
        write_scene_step_bytes_with_unit(&[("base_plate", &base), ("brass_pin", &pin)], Unit::Millimeter)
            .unwrap(),
    )
    .unwrap();
    let stats = verify_step_brep(&asm_step, 1e-5);
    assert_eq!(stats.solids, 2);
    assert!(asm_step.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('base_plate'"));
    assert!(asm_step.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('brass_pin'"));
    assert!(asm_step.contains("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION"));
    assert!(asm_step.contains("COLOUR_RGB('steel',0.550000,0.680000,0.850000)"));
    assert!(asm_step.contains("COLOUR_RGB('red_top',0.850000,0.200000,0.200000)"));
    assert!(asm_step.contains("COLOUR_RGB('brass',0.860000,0.670000,0.250000)"));
    assert!(asm_step.contains("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION"));
}
