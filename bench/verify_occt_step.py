#!/usr/bin/env python3
"""OpenCASCADE Technology (OCCT) external verification suite for Sculta analytic B-Rep STEP exports.

Usage:
    # Run the full 20-part analytic CAD suite + XCAF colored assembly + 3 live OCCT B-Rep edits:
    uv run --python 3.12 --with cadquery-ocp python bench/verify_occt_step.py --suite

    # Validate one or more existing .step files:
    uv run --python 3.12 --with cadquery-ocp python bench/verify_occt_step.py part1.step part2.step
"""

from __future__ import annotations

import argparse
import math
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

from OCP.Bnd import Bnd_Box
from OCP.BRep import BRep_Tool
from OCP.BRepAdaptor import BRepAdaptor_Curve, BRepAdaptor_Surface
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepCheck import BRepCheck_Analyzer
from OCP.BRepFilletAPI import BRepFilletAPI_MakeFillet
from OCP.BRepGProp import BRepGProp
from OCP.BRepPrimAPI import BRepPrimAPI_MakeCylinder
from OCP.GeomAbs import (
    GeomAbs_BSplineCurve,
    GeomAbs_Circle,
    GeomAbs_Cone,
    GeomAbs_Cylinder,
    GeomAbs_Ellipse,
    GeomAbs_Line,
    GeomAbs_Plane,
    GeomAbs_Sphere,
    GeomAbs_Torus,
)
from OCP.gp import gp_Ax2, gp_Dir, gp_Pnt
from OCP.GProp import GProp_GProps
from OCP.IFSelect import IFSelect_RetDone
from OCP.Quantity import Quantity_Color, Quantity_TOC_sRGB
from OCP.STEPCAFControl import STEPCAFControl_Reader
from OCP.STEPControl import STEPControl_Reader
from OCP.TCollection import TCollection_ExtendedString
from OCP.TDataStd import TDataStd_Name
from OCP.TDF import TDF_ChildIterator
from OCP.TDocStd import TDocStd_Document
from OCP.TopAbs import (
    TopAbs_EDGE,
    TopAbs_FACE,
    TopAbs_SHELL,
    TopAbs_SOLID,
    TopAbs_VERTEX,
    TopAbs_WIRE,
)
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS
from OCP.XCAFDoc import (
    XCAFDoc_ColorGen,
    XCAFDoc_ColorSurf,
    XCAFDoc_DocumentTool,
)

SURF_NAMES = {
    GeomAbs_Plane: "Plane",
    GeomAbs_Cylinder: "Cylinder",
    GeomAbs_Cone: "Cone",
    GeomAbs_Sphere: "Sphere",
    GeomAbs_Torus: "Torus",
}

CURVE_NAMES = {
    GeomAbs_Line: "Line",
    GeomAbs_Circle: "Circle",
    GeomAbs_Ellipse: "Ellipse",
    GeomAbs_BSplineCurve: "BSpline",
}


@dataclass(frozen=True)
class SuiteCase:
    name: str
    script: str
    expected_surfaces: dict[str, int]
    expected_volume: float | None = None
    volume_rel_tol: float = 0.015
    expected_bbox_size: tuple[float, float, float] | None = None
    forbid_bspline: bool = False
    scene: bool = False


SUITE_CASES: list[SuiteCase] = [
    SuiteCase(
        name="flange_4_bore",
        script="""units("mm")
flange = box(40, 20, 4)
  | mat("steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(5, 10, segs=32))
  | cut(cyl(2.5, 10, segs=32), at=[(-14,-5,0), (-14,5,0), (14,-5,0), (14,5,0)])
""",
        expected_surfaces={"Plane": 6, "Cylinder": 5},
        expected_volume=40 * 20 * 4 - math.pi * (5**2 + 4 * 2.5**2) * 4,
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="pipe_hollow",
        script="""units("mm")
p = pipe(10, 6, 25, segs=32)
""",
        expected_surfaces={"Plane": 2, "Cylinder": 2},
        expected_volume=math.pi * (10**2 - 6**2) * 25,
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="beveled_enclosure",
        script="""units("mm")
enc = box(40, 20, 10) | bevel("vertical", 3.0, segs=8) | shell(1.5, open_top=true)
""",
        expected_surfaces={"Plane": 11, "Cylinder": 8},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="cone_pointed",
        script="""units("mm")
c = cone(10, 0, 20, segs=32)
""",
        expected_surfaces={"Plane": 1, "Cone": 1},
        expected_volume=(1.0 / 3.0) * math.pi * 10**2 * 20,
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="frustum_bored",
        script="""units("mm")
f = cone(12, 6, 20, segs=32) | cut(cyl(3, 30, segs=32))
""",
        expected_surfaces={"Plane": 2, "Cone": 1, "Cylinder": 1},
        expected_volume=(1.0 / 3.0) * math.pi * 20 * (12**2 + 12 * 6 + 6**2) - math.pi * 3**2 * 20,
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="sphere_solid",
        script="""units("mm")
s = sphere(10, segs=32)
""",
        expected_surfaces={"Sphere": 2},
        expected_volume=(4.0 / 3.0) * math.pi * 10**3,
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="torus_solid",
        script="""units("mm")
t = torus(15, 4, segs=32)
""",
        expected_surfaces={"Torus": 4},
        expected_volume=2.0 * (math.pi**2) * 15 * (4**2),
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="cross_pipe_tee",
        script="""units("mm")
tee = cyl(10, 40, segs=32) | cut(cyl(5, 30, segs=32, axis=x))
""",
        expected_surfaces={"Plane": 2, "Cylinder": 2},
    ),
    SuiteCase(
        name="equal_radius_tee",
        script="""units("mm")
tee = cyl(8, 36, segs=32) | add(cyl(8, 36, segs=32, axis=x))
""",
        expected_surfaces={"Plane": 4, "Cylinder": 4},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="oblique_miter",
        script="""units("mm")
m = pipe(10, 7, 30, segs=32) | cut(box(40, 40, 40) | rot(0, 45, 0) | move(0, 0, 32))
""",
        expected_surfaces={"Plane": 3, "Cylinder": 2},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="chamfered_cyl",
        script="""units("mm")
c = cyl(12, 20, segs=32) | bevel("top_rim", 2.0, segs=1)
""",
        expected_surfaces={"Plane": 2, "Cylinder": 1, "Cone": 1},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="hex_nut",
        script="""units("mm")
nut = cyl(10, 8, segs=6) | cut(cyl(4, 16, segs=32))
""",
        expected_surfaces={"Plane": 8, "Cylinder": 1},
        expected_volume=(3 * math.sqrt(3) / 2) * 10**2 * 8 - math.pi * 4**2 * 8,
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="mixed_subsurf_bore",
        script="""units("mm")
part = box(20, 20, 12) | subsurf(1, crease=false) | cut(cyl(4, 24, segs=32))
""",
        expected_surfaces={"Cylinder": 1},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="tube_elbow",
        script="""units("mm")
elbow = tube([(0, 0, 0), (20, 0, 0), (20, 20, 0)], r=4, segs=24)
""",
        expected_surfaces={"Plane": 2, "Cylinder": 2},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="arc_tube_handle",
        script="""units("mm")
handle = arc_tube(center=(0, 0, 0), rx=15, rz=15, start=0, end=180, r=3, segs=24)
""",
        expected_surfaces={"Plane": 2, "Torus": 1},
        expected_volume=math.pi * 15 * math.pi * (3**2),
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="bevel_all_block",
        script="""units("mm")
blk = box(30, 20, 12) | bevel("all", 2.0) | cut(cyl(4, 24, segs=32))
""",
        expected_surfaces={"Plane": 26, "Cylinder": 1},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="coaxial_dome_pipe",
        script="""units("mm")
dome = cyl(10, 20, segs=32) | add(sphere(12, segs=32), at=(0, 0, 10))
""",
        expected_surfaces={"Plane": 1, "Cylinder": 1, "Sphere": 1},
        forbid_bspline=True,
    ),
    SuiteCase(
        name="hollow_sphere",
        script="""units("mm")
s = sphere(10, segs=32) | cut(sphere(5, segs=32))
""",
        expected_surfaces={"Sphere": 4},
        expected_volume=(4.0 / 3.0) * math.pi * (10**3 - 5**3),
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="two_hollow_blocks",
        script="""units("mm")
b = box(20, 20, 20) | cut(cyl(4, 10, segs=32)) | array(2, (30, 0, 0))
""",
        expected_surfaces={"Plane": 16, "Cylinder": 2},
        expected_volume=2 * (20**3 - math.pi * 4**2 * 10),
        volume_rel_tol=1e-4,
        forbid_bspline=True,
    ),
    SuiteCase(
        name="imperial_flange",
        script="""units("in")
flange = box(2.0, 1.0, 0.25) | cut(cyl(0.25, 1.0, segs=32))
""",
        expected_surfaces={"Plane": 6, "Cylinder": 1},
        # OCCT normalizes STEP inch files into mm internally: 2 in = 50.8 mm, 1 in = 25.4 mm, 0.25 in = 6.35 mm.
        expected_bbox_size=(50.8, 25.4, 6.35),
        forbid_bspline=True,
    ),
]


def collect_unique(shape, shape_type):
    exp = TopExp_Explorer(shape, shape_type)
    items = []
    while exp.More():
        cur = exp.Current()
        if not any(cur.IsSame(prev) for prev in items):
            items.append(cur)
        exp.Next()
    return items


def dump_brep_statuses(analyzer, shape, label):
    res = analyzer.Result(shape)
    if res is None:
        return []
    return [f"{label}:{st}" for st in res.Status() if "NoError" not in str(st)]


def load_step(path: Path):
    reader = STEPControl_Reader()
    status = reader.ReadFile(str(path))
    if status != IFSelect_RetDone:
        raise RuntimeError(f"STEPControl_Reader ReadFile status={status} for {path}")
    n_roots = reader.TransferRoots()
    return reader.OneShape(), n_roots


def is_periodic_seam_edge(edge, faces) -> bool:
    for f_shape in faces:
        if BRep_Tool.IsClosed_s(edge, TopoDS.Face(f_shape)):
            return True
    return False


def inspect_step(path: Path, case: SuiteCase | None = None) -> bool:
    try:
        shape, n_roots = load_step(path)
    except Exception as exc:
        print(f"FAIL [{path.name}]: {exc}")
        return False

    analyzer = BRepCheck_Analyzer(shape, True)
    valid = analyzer.IsValid()

    solids = collect_unique(shape, TopAbs_SOLID)
    shells = collect_unique(shape, TopAbs_SHELL)
    faces = collect_unique(shape, TopAbs_FACE)
    wires = collect_unique(shape, TopAbs_WIRE)
    edges = collect_unique(shape, TopAbs_EDGE)
    verts = collect_unique(shape, TopAbs_VERTEX)

    surf_counts: dict[str, int] = {}
    cyl_radii: list[float] = []
    cone_info: list[tuple[float, float]] = []
    for f_shape in faces:
        face = TopoDS.Face(f_shape)
        adapt = BRepAdaptor_Surface(face, True)
        st = adapt.GetType()
        sname = SURF_NAMES.get(st, str(st))
        surf_counts[sname] = surf_counts.get(sname, 0) + 1
        if st == GeomAbs_Cylinder:
            cyl_radii.append(round(adapt.Cylinder().Radius(), 4))
        elif st == GeomAbs_Cone:
            c = adapt.Cone()
            cone_info.append((round(c.RefRadius(), 4), round(math.degrees(c.SemiAngle()), 2)))

    curve_counts: dict[str, int] = {}
    seam_count = 0
    for e_shape in edges:
        edge = TopoDS.Edge(e_shape)
        if BRep_Tool.Degenerated_s(edge):
            continue
        if is_periodic_seam_edge(edge, faces):
            seam_count += 1
            continue
        try:
            adapt = BRepAdaptor_Curve(edge)
            cname = CURVE_NAMES.get(adapt.GetType(), str(adapt.GetType()))
        except Exception:
            cname = "Other"
        curve_counts[cname] = curve_counts.get(cname, 0) + 1

    vprops = GProp_GProps()
    BRepGProp.VolumeProperties_s(shape, vprops)
    vol = vprops.Mass()

    sprops = GProp_GProps()
    BRepGProp.SurfaceProperties_s(shape, sprops)
    area = sprops.Mass()

    bbox = Bnd_Box()
    BRepBndLib.AddOptimal_s(shape, bbox)
    pmin, pmax = bbox.CornerMin(), bbox.CornerMax()
    size_xyz = (pmax.X() - pmin.X(), pmax.Y() - pmin.Y(), pmax.Z() - pmin.Z())

    errors: list[str] = []
    if not valid:
        for lbl, coll in [
            ("SOLID", solids),
            ("SHELL", shells),
            ("FACE", faces),
            ("WIRE", wires),
            ("EDGE", edges),
            ("VERT", verts),
        ]:
            for idx, s in enumerate(coll):
                if not analyzer.IsValid(s):
                    st_list = dump_brep_statuses(analyzer, s, f"{lbl}[{idx}]")
                    errors.extend(st_list if st_list else [f"{lbl}[{idx}]:invalid"])

    step_text = path.read_text(encoding="utf-8", errors="ignore")
    step_bsplines = step_text.count("B_SPLINE_CURVE")

    if case is not None:
        for surf_name, min_count in case.expected_surfaces.items():
            got = surf_counts.get(surf_name, 0)
            if got < min_count:
                errors.append(f"expected >={min_count} {surf_name} faces, got {got}")
        if case.expected_volume is not None:
            rel_err = abs(vol - case.expected_volume) / max(abs(case.expected_volume), 1e-9)
            if rel_err > case.volume_rel_tol:
                errors.append(
                    f"volume mismatch: got {vol:.4f}, expected {case.expected_volume:.4f} (rel={rel_err:.5f})"
                )
        if case.expected_bbox_size is not None:
            for ax_i, (got_s, exp_s) in enumerate(zip(size_xyz, case.expected_bbox_size)):
                if abs(got_s - exp_s) > 0.05:
                    errors.append(f"bbox axis {ax_i}: got {got_s:.4f}, expected {exp_s:.4f}")
        if case.forbid_bspline and step_bsplines > 0:
            errors.append(f"expected 0 STEP B_SPLINE_CURVE entities, found {step_bsplines}")

    passed = valid and not errors
    tag = "PASS (OCCT BRepCheck=VALID)" if passed else f"FAIL ({len(errors)} issues)"
    print(f"\n=== {path.name} === {tag}")
    print(
        f"  roots={n_roots} solids={len(solids)} shells={len(shells)} "
        f"faces={len(faces)} edges={len(edges)} (occt_seams={seam_count}) verts={len(verts)}"
    )
    print(
        f"  volume={vol:.4f}  surface_area={area:.4f}  "
        f"size=[{size_xyz[0]:.2f},{size_xyz[1]:.2f},{size_xyz[2]:.2f}]"
    )
    print(f"  surfaces={surf_counts}  cyl_radii={sorted(cyl_radii)}  cones={cone_info}")
    print(f"  step_curves={curve_counts}  step_bsplines={step_bsplines}")
    if errors:
        print(f"  ERRORS (first 12): {errors[:12]}")
    return passed


def verify_xcaf_colored_assembly(sculta_bin: Path, work_dir: Path) -> bool:
    print("\n=== OpenCASCADE XCAF Colored Multi-Part Assembly Verification ===")
    script = """units("mm")
base_plate = box(50, 30, 5)
  | mat("anodized_slate", color=(0.24, 0.34, 0.48), metallic=0.8, roughness=0.3)
  | bevel("vertical", 4.0, segs=8)
  | cut(cyl(6, 12, segs=32))
  | cut(cyl(2.5, 12, segs=32), at=[(-18, -9, 0), (-18, 9, 0), (18, -9, 0), (18, 9, 0)])

brass_collar = pipe(9, 6, 10, segs=32)
  | mat("brass", color=(0.86, 0.67, 0.25), metallic=0.9, roughness=0.25)
  | on(base_plate)

steel_pin = cyl(5.8, 22, segs=32)
  | mat("crimson_cap", color=(0.82, 0.22, 0.24), metallic=0.2, roughness=0.35)
  | bevel("top_rim", 1.2, segs=1)
  | move(0, 0, 8)
"""
    step_path = work_dir / "colored_assembly.step"
    res = subprocess.run(
        [str(sculta_bin), "eval", "--strict", "--scene", "--out", str(step_path)],
        input=script,
        text=True,
        capture_output=True,
        check=False,
    )
    if res.returncode != 0:
        print(f"  FAIL: sculta eval exited {res.returncode}\n{res.stderr}")
        return False

    # 1. Verify BRepCheck validity of entire assembly
    shape, _ = load_step(step_path)
    valid = BRepCheck_Analyzer(shape, True).IsValid()
    solids = collect_unique(shape, TopAbs_SOLID)
    if not valid or len(solids) != 3:
        print(f"  FAIL: assembly BRepCheck valid={valid}, solids={len(solids)} (expected 3)")
        return False

    # 2. Verify XCAF assembly product names + sRGB colors via STEPCAFControl_Reader
    doc = TDocStd_Document(TCollection_ExtendedString("MDTV-XCAF"))
    caf = STEPCAFControl_Reader()
    caf.SetColorMode(True)
    caf.SetNameMode(True)
    st = caf.ReadFile(str(step_path))
    if st != IFSelect_RetDone or not caf.Transfer(doc):
        print(f"  FAIL: STEPCAFControl_Reader failed (status={st})")
        return False

    shape_tool = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
    color_tool = XCAFDoc_DocumentTool.ColorTool_s(doc.Main())

    names: list[str] = []
    colors: list[tuple[float, float, float]] = []

    def label_name(lbl) -> str:
        attr = TDataStd_Name()
        if lbl.FindAttribute(TDataStd_Name.GetID_s(), attr):
            return attr.Get().ToExtString()
        return ""

    it = TDF_ChildIterator(doc.Main(), True)
    while it.More():
        lbl = it.Value()
        nm = label_name(lbl)
        if nm:
            names.append(nm)
        if shape_tool.IsShape_s(lbl):
            sh = shape_tool.GetShape_s(lbl)
            c = Quantity_Color()
            if color_tool.GetColor(sh, XCAFDoc_ColorSurf, c) or color_tool.GetColor(sh, XCAFDoc_ColorGen, c):
                r, g, b = c.Values(Quantity_TOC_sRGB)
                rgb = (round(r, 2), round(g, 2), round(b, 2))
                if rgb not in colors:
                    colors.append(rgb)
        it.Next()

    # Also check colors directly on transferred solids via ColorTool
    for s in solids:
        c = Quantity_Color()
        if color_tool.GetColor(s, XCAFDoc_ColorSurf, c) or color_tool.GetColor(s, XCAFDoc_ColorGen, c):
            r, g, b = c.Values(Quantity_TOC_sRGB)
            rgb = (round(r, 2), round(g, 2), round(b, 2))
            if rgb not in colors:
                colors.append(rgb)

    expected_names = {"base_plate", "brass_collar", "steel_pin"}
    found_names = expected_names.intersection(set(names))
    ok = valid and len(solids) == 3 and found_names == expected_names and len(colors) >= 3
    print(
        f"  colored_assembly.step: {'PASS' if ok else 'FAIL'} "
        f"(solids={len(solids)}, names={sorted(found_names)}, xcaf_colors={colors})"
    )
    return ok


def run_downstream_occt_edits(sample_dir: Path) -> bool:
    print("\n=== Downstream OpenCASCADE Live B-Rep Edit Verification ===")
    all_ok = True

    # 1. Fillet all 10 circular bore edges on flange_4_bore.step -> must produce 10 analytic Torus faces
    flange, _ = load_step(sample_dir / "flange_4_bore.step")
    mk_f = BRepFilletAPI_MakeFillet(flange)
    n_circ = 0
    for e_shape in collect_unique(flange, TopAbs_EDGE):
        e = TopoDS.Edge(e_shape)
        if BRepAdaptor_Curve(e).GetType() == GeomAbs_Circle:
            mk_f.Add(0.5, e)
            n_circ += 1
    mk_f.Build()
    flange_ok = mk_f.IsDone()
    if flange_ok:
        filleted = mk_f.Shape()
        flange_ok = BRepCheck_Analyzer(filleted, True).IsValid()
        torus_count = sum(
            1
            for f in collect_unique(filleted, TopAbs_FACE)
            if BRepAdaptor_Surface(TopoDS.Face(f), True).GetType() == GeomAbs_Torus
        )
        flange_ok = flange_ok and torus_count == n_circ and torus_count == 10
        print(
            f"  [1] flange_4_bore BRepFilletAPI_MakeFillet(r=0.5): "
            f"{'PASS' if flange_ok else 'FAIL'} (filleted_edges={n_circ}, torus_faces={torus_count})"
        )
    else:
        print("  [1] flange_4_bore BRepFilletAPI_MakeFillet(r=0.5): FAIL (Build not done)")
    all_ok &= flange_ok

    # 2. Native OCCT boolean cut on cross_pipe_tee.step
    tee, _ = load_step(sample_dir / "cross_pipe_tee.step")
    tool_cyl = BRepPrimAPI_MakeCylinder(
        gp_Ax2(gp_Pnt(0.0, -25.0, 10.0), gp_Dir(0.0, 1.0, 0.0)), 3.0, 50.0
    ).Shape()
    cut_op = BRepAlgoAPI_Cut(tee, tool_cyl)
    cut_op.Build()
    cut_ok = cut_op.IsDone()
    if cut_ok:
        cut_shape = cut_op.Shape()
        cut_ok = BRepCheck_Analyzer(cut_shape, True).IsValid()
        vp0, vp1 = GProp_GProps(), GProp_GProps()
        BRepGProp.VolumeProperties_s(tee, vp0)
        BRepGProp.VolumeProperties_s(cut_shape, vp1)
        cut_ok = cut_ok and (0 < vp1.Mass() < vp0.Mass())
        print(
            f"  [2] cross_pipe_tee BRepAlgoAPI_Cut(r=3.0): "
            f"{'PASS' if cut_ok else 'FAIL'} (vol {vp0.Mass():.1f} -> {vp1.Mass():.1f})"
        )
    else:
        print("  [2] cross_pipe_tee BRepAlgoAPI_Cut(r=3.0): FAIL (Build not done)")
    all_ok &= cut_ok

    # 3. Fillet bottom outer perimeter of beveled_enclosure.step
    enc, _ = load_step(sample_dir / "beveled_enclosure.step")
    enc_edges = []
    for e_shape in collect_unique(enc, TopAbs_EDGE):
        e = TopoDS.Edge(e_shape)
        c = BRepAdaptor_Curve(e)
        p_mid = c.Value(0.5 * (c.FirstParameter() + c.LastParameter()))
        enc_edges.append((p_mid.Z(), e))
    z_min = min(z for z, _ in enc_edges)
    mk_e = BRepFilletAPI_MakeFillet(enc)
    n_bot = 0
    for z, e in enc_edges:
        if abs(z - z_min) < 0.05:
            mk_e.Add(0.8, e)
            n_bot += 1
    mk_e.Build()
    enc_ok = mk_e.IsDone() and n_bot > 0
    if enc_ok:
        enc_filleted = mk_e.Shape()
        enc_ok = BRepCheck_Analyzer(enc_filleted, True).IsValid()
        torus_c = sum(
            1
            for f in collect_unique(enc_filleted, TopAbs_FACE)
            if BRepAdaptor_Surface(TopoDS.Face(f), True).GetType() == GeomAbs_Torus
        )
        print(
            f"  [3] beveled_enclosure BRepFilletAPI_MakeFillet(r=0.8): "
            f"{'PASS' if enc_ok else 'FAIL'} (bot_edges={n_bot}, torus_corners={torus_c})"
        )
    else:
        print("  [3] beveled_enclosure BRepFilletAPI_MakeFillet(r=0.8): FAIL")
    all_ok &= enc_ok

    return all_ok


def resolve_sculta_bin(explicit: str | None) -> Path:
    if explicit:
        p = Path(explicit)
        if not p.exists():
            raise FileNotFoundError(f"sculta binary not found at {p}")
        return p
    repo_root = Path(__file__).resolve().parent.parent
    for cand in [
        repo_root / "target" / "release" / "sculta",
        repo_root / "target" / "debug" / "sculta",
    ]:
        if cand.exists():
            return cand
    on_path = shutil.which("sculta")
    if on_path:
        return Path(on_path)
    raise FileNotFoundError("Could not locate sculta binary; build with `cargo build --release` or pass --sculta")


def run_suite(sculta_bin: Path, out_dir: Path | None) -> bool:
    tmp_ctx = tempfile.TemporaryDirectory(prefix="sculta_occt_step_") if out_dir is None else None
    work_dir = Path(tmp_ctx.name) if tmp_ctx is not None else out_dir
    assert work_dir is not None
    work_dir.mkdir(parents=True, exist_ok=True)

    try:
        all_ok = True
        for case in SUITE_CASES:
            step_path = work_dir / f"{case.name}.step"
            cmd = [str(sculta_bin), "eval", "--strict", "--out", str(step_path)]
            if case.scene:
                cmd.append("--scene")
            res = subprocess.run(
                cmd,
                input=case.script,
                text=True,
                capture_output=True,
                check=False,
            )
            if res.returncode != 0:
                print(f"FAIL [{case.name}]: sculta eval exited {res.returncode}\n{res.stderr}")
                all_ok = False
                continue
            all_ok &= inspect_step(step_path, case=case)

        all_ok &= verify_xcaf_colored_assembly(sculta_bin, work_dir)

        if all_ok:
            all_ok &= run_downstream_occt_edits(work_dir)

        print(f"\nSUMMARY: {'ALL PASSED' if all_ok else 'FAILURES DETECTED'}")
        return all_ok
    finally:
        if tmp_ctx is not None:
            tmp_ctx.cleanup()


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify Sculta STEP exports with OpenCASCADE (cadquery-ocp).")
    parser.add_argument("files", nargs="*", type=Path, help="STEP files to validate")
    parser.add_argument("--suite", action="store_true", help="Generate and verify the 20-part analytic CAD suite + XCAF assembly + live OCCT edits")
    parser.add_argument("--sculta", type=str, default=None, help="Path to sculta CLI binary (default: ./target/release/sculta)")
    parser.add_argument("--out-dir", type=Path, default=None, help="Optional directory to keep generated suite STEP files")
    args = parser.parse_args()

    if not args.suite and not args.files:
        parser.error("Provide --suite and/or one or more .step file paths.")

    ok = True
    if args.suite:
        sculta_bin = resolve_sculta_bin(args.sculta)
        ok &= run_suite(sculta_bin, args.out_dir)

    for path in args.files:
        ok &= inspect_step(path)

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
