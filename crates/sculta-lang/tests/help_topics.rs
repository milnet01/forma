//! The built-in help names every command a script can use, and its examples work.

use sculta_core::Scene;
use sculta_lang::{eval_script, spec_topic, Dialect};

fn eval(src: &str) -> Result<Scene, String> {
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(&mut scene, Dialect::Pipe, src).map_err(|e| format!("{src}\n{e}"))?;
    Ok(scene)
}

/// The command names of the parser's own argument tables.
fn accepted_commands() -> Vec<String> {
    let src = include_str!("../src/pipeline.rs");
    let mut names = Vec::new();
    for table in ["fn allowed_call_kwargs(", "fn allowed_pipe_kwargs("] {
        let start = src.find(table).expect(table);
        let body = &src[start..start + src[start..].find("\n}\n").expect(table)];
        let mut arm = String::new();
        for line in body.lines() {
            // A match arm sits at eight spaces; its argument lists sit deeper.
            if line.starts_with("        \"") || !arm.is_empty() {
                arm.push_str(line);
            }
            if let Some((left, _)) = arm.split_once("=>") {
                names.extend(left.split('"').skip(1).step_by(2).map(str::to_string));
                arm.clear();
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

#[test]
fn every_command_has_help() {
    let names = accepted_commands();
    assert!(names.len() > 150, "found only {}: {names:?}", names.len());
    let missing: Vec<_> = names.iter().filter(|n| spec_topic(n).is_err()).collect();
    assert!(missing.is_empty(), "no help text names {missing:?}");

    // The line that explains the command, not one that only uses it.
    for (name, want) in [
        ("box", "box(sx,sy,sz)"),
        ("cyl", "cyl(r,h,"),
        ("pipe", "pipe(ro,ri,h)"),
        ("cut", "cut(b,at=)"),
        ("add", "add(b,at=)"),
        ("rot", "rot(rx,ry,rz)"),
        ("mat", "mat(name,color="),
        ("array", "array(n,step)"),
        ("tube", "tube([(x,y,z)..],r=)"),
        ("extrude2d", "extrude2d([(x,y)..],d0,d1"),
        ("nurbs", "degree=3"),
        ("fillet2d", "fillet2d(r, segs=6)"),
        ("map_surface", "map_surface(target, mode="),
        ("inst", "inst(proto, at="),
        ("min", "`min(..)`"),
        ("hull", "convex"),
        ("size_y", "size_y(part)"),
        ("cylinder", "cylinder prism = cyl"),
        ("sin", "sqrt sin cos"),
        ("assert", "assert <expr>"),
        ("def", "def f(a=1)=expr"),
    ] {
        let help = spec_topic(name).unwrap();
        assert!(help.contains(want), "{name}: {help}");
    }
    let err = spec_topic("watertight").unwrap_err();
    assert!(err.contains("unknown spec topic") && err.contains("more"), "{err}");
}

#[test]
fn examples_of_the_more_topic_work() {
    for src in [
        "p=ellipsoid(3,2,1,segs=32,rings=16)",
        "p=capsule(1,4,segs=32,axis=x)\nassert size_x(p) == 6",
        "p=hull([(0,0,0),(4,0,0),(0,4,0),(0,0,4)])",
        "p=[sphere(1),sphere(1,at=(5,0,0))] | hull()",
        "p=facets([(0,0,0),(4,0,0),(4,4,1),(0,4,1)],[(0,1,2,3)],t=0.2)",
        "p=nurbs_surface([[(0,0,0),(2,0,1),(4,0,0)],[(0,2,1),(2,2,3),(4,2,1)],[(0,4,0),(2,4,1),(4,4,0)]],t=0.1)",
        "p=heightfield([[1,2,1],[2,3,2],[1,2,1]],cell=2,base=0,z_scale=1)",
        "p=conform([(-1,-1),(1,-1),(1,1),(-1,1)],onto=sphere(5,segs=64,rings=32),t=0.2,dir=(0,0,-1))",
        "p=bevel_gear(20,m=1,cone=45,bore=2)",
        "p=worm(1,starts=1,length=12)",
        "p=superellipse(5,3,n=4) | extrude2d(0,2)",
        "p=lens(6,2) | extrude2d(0,2)",
        "p=tube(spline([(0,0,0),(2,2,1),(4,0,2)],segs=12),r=0.3)",
        "p=[box(1,1,1),box(1,1,1,at=(3,0,0))] | merge()\nassert volume(p) == 2",
        "p=box(10,10,4) | imprint([(-2,-2),(2,-2),(2,2),(-2,2)],faces=top,tag=\"logo\") | extrude(\"tag:logo\",1)\nassert size_z(p) == 5",
        "p=box(10,2,10) | grid_on(front,du=2,dv=2,w=0.2,d=0.3)",
        "p=box(4,4,4) | offset(0.5)\nassert size_x(p) > 4",
        "p=box(4,4,4) | box_uv(scale=0.5,axis=z,rect=(0,0,0.5,1))",
        "p=box(4,4,4) | extrude(\"max_x\",1)\nassert size_x(p) == 5",
        "p=box(4,4,4) | color(1,0,0,faces=\"z>1\")",
        "p=box(4,4,4) | color(1,0,0,faces=slope(80,100))",
        "p=box(4,4,4) | bevel(between(top,slope(80,100)),0.3)",
        "p=box(4,4,4) | bevel(on(top),0.3)",
        "p=box(4,4,4) | bevel(\"sharp:60\",0.3)",
        "p=box(4,4,4) | bevel(horizontal,0.3)",
        "p=box(lerp(1,3,0.5),clamp(9,1,4),smoothstep(0,1,0.5)+1)\nassert size_y(p) == 4",
        "p=[box(1,1,1,at=(x,0,0)) for x in concat(linspace(0,4,3),rev([10,7]))] | merge()\nassert volume(p) == 5",
        "p=box(hypot(3,4),pow(2,3),sign(2)+exp(0)+rand(1,seed=2))",
        "camera(eye=(20,-20,15),fov=35,name=\"main\")\nlight(\"spot\",at=(4,-4,6),inner_cone=15,outer_cone=30)\nsun(at=(4,-4,6),intensity=1)\np=box(1,1,1)",
        "chord_tol(0.01)\ncheckpoint(\"a\")\np=box(1,1,1)\nrollback(\"a\")\nq=cyl(10,2)",
    ] {
        let scene = eval(src).unwrap_or_else(|e| panic!("{e}"));
        assert!(scene.last_part_name().is_some(), "{src}");
    }
}

#[test]
fn facets_takes_triangles_written_as_tuples() {
    let scene = eval(
        "p=facets([(0,0,0),(4,0,0),(4,4,0),(0,4,0),(2,2,3)],[(3,2,1,0),(0,1,4),(1,2,4),(2,3,4),(3,0,4)])\n\
         assert volume(p) == 16",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(scene.get_part("p").unwrap().faces.len(), 5);
}

#[test]
fn assert_takes_and_or_not() {
    let part = "p=box(2,3,4)\n";
    for good in ["size_x(p)==2 and size_y(p)==3", "size_x(p)==9 or size_y(p)==3", "not size_x(p)==9, \"wide\""] {
        eval(&format!("{part}assert {good}")).unwrap_or_else(|e| panic!("{e}"));
    }
    for bad in ["size_x(p)==2 and size_y(p)==9", "size_x(p)==9 or size_y(p)==9", "not size_x(p)==2, \"wide\""] {
        let err = eval(&format!("{part}assert {bad}")).unwrap_err();
        assert!(err.contains("assert"), "{err}");
    }
    // One comparison still reports both of its values.
    let err = eval(&format!("{part}assert size_x(p) == 9")).unwrap_err();
    assert!(err.contains('2') && err.contains('9'), "{err}");
}
