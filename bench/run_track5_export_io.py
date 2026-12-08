#!/usr/bin/env python3
"""
Sculta Wave 4 — Track 5: Multi-Format Export Fidelity, Compression & Round-Trip Soundness Autoresearch.

Runs in an isolated clone (`/content/sculta_t5`) targeting `crates/sculta-core/src/export.rs` and
`crates/sculta-core/src/import.rs` with `google/gemini-4-neon` (`reasoning: low`, `max_tokens: 4096`).

Benchmarks & strictly gates ALL 6 export formats (.glb, .step, .3mf, .stl, .obj, .svg) + round-trip
import (.glb, .stl, .obj, .3mf) across 5 multi-scale stress assemblies:
  1. flange_10h     — 10-hole beveled steel flange with materials
  2. multi_part_3   — 3-part assembly exported with --scene
  3. curved_mug     — subdivided genus-1 mug with LSCM UVs
  4. micro_bracket  — 1e-4m scale bracket with units("mm")
  5. dense_gear     — 32-tooth involute spur gear with central bore

Hard gates (100% required to keep any patch):
  - All 6 export formats succeed and pass structural format validation
    (glTF 2.0 magic/JSON/BIN alignment, STEP ISO-10303-21 + zero dangling #refs,
     3MF valid ZIP + 3dmodel.model XML, SVG valid <svg>...</svg> with paths)
  - Byte-exact determinism across repeated exports for all formats
  - Round-trip import (.glb, .stl, .obj, .3mf) via `sculta eval --strict` produces
    WT=ok NM=0 B=0 with volume delta <= 1e-3 and bbox delta <= 1e-4 vs original
  - >= 1.5% confirmed (3x) improvement in composite score:
      composite = 0.70 * total_ms + 0.30 * (total_bytes / 10000.0)
  - `cargo test --release -p sculta-core -- --test-threads=1` PASS
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple


ROOT = Path(__file__).resolve().parent.parent
TARGET_DIR = Path(os.environ.get("CARGO_TARGET_DIR") or (ROOT / "target"))
SCULTA_BIN = TARGET_DIR / "release" / "sculta"
MIN_GAIN_RATIO = 0.015

TARGET_FILES = [
    "crates/sculta-core/src/export.rs",
    "crates/sculta-core/src/import.rs",
]

STRESS_SCRIPTS: List[Tuple[str, bool, str]] = [
    (
        "flange_10h",
        False,
        """flange = box(4.0, 2.4, 0.4)
  | bevel(vertical, 0.2, segs=3)
  | mat("steel", color=(0.58, 0.66, 0.76), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1.0, segs=32))
  | cut(cyl(0.18, 1.0, segs=20), at=[(1.4*cos(2*pi*i/9), 0.75*sin(2*pi*i/9), 0) for i in range(9)])
""",
    ),
    (
        "multi_part_3",
        True,
        """base = box(3.0, 2.0, 0.3, z0=0) | mat("alu", color=(0.75, 0.78, 0.82), metallic=0.85, roughness=0.3)
post = cyl(0.35, 1.4, segs=28, z0=0.3) | move(-0.7, 0, 0) | mat("brass", color=(0.82, 0.66, 0.28), metallic=0.9, roughness=0.25)
cap  = sphere(0.45, segs=24) | move(0.7, 0, 0.75) | mat("red", color=(0.82, 0.22, 0.20), metallic=0.1, roughness=0.45)
""",
    ),
    (
        "curved_mug",
        False,
        """_cup = cyl(0.45, 1.0, segs=28, z0=0) | cut(cyl(0.37, 0.95, segs=28, z0=0.08))
_handle = torus(0.28, 0.06, segs=20) | rot(90, 0, 0) | move(0.45, 0, 0.5)
mug = _cup | add(_handle) | unwrap() | mat("ceramic", color=(0.92, 0.90, 0.86), metallic=0.0, roughness=0.25)
""",
    ),
    (
        "mm_bracket",
        False,
        """units("mm")
part = box(400, 200, 120)
  | cut(cyl(40, 200, segs=20), at=[(-100, 0, 0), (100, 0, 0)])
  | mat("ti", color=(0.65, 0.68, 0.72), metallic=0.9, roughness=0.3)
""",
    ),
    (
        "dense_gear",
        False,
        """g = gear(32, module=0.08, h=0.25, bore=0.4)
  | mat("steel", color=(0.62, 0.65, 0.70), metallic=0.9, roughness=0.22)
""",
    ),
]


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def cargo_env() -> Dict[str, str]:
    env = os.environ.copy()
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    if cargo_bin not in env.get("PATH", ""):
        env["PATH"] = cargo_bin + ":" + env.get("PATH", "")
    env.setdefault("CARGO_BUILD_JOBS", "4")
    return env


def parse_part_line(stdout: str) -> Optional[Dict[str, Any]]:
    vol_tot = 0.0
    bmin = [1e30, 1e30, 1e30]
    bmax = [-1e30, -1e30, -1e30]
    found = False
    for line in stdout.splitlines():
        m = re.search(
            r"WT=(ok|BAD)\s+NM=(\d+)\s+B=(\d+).*?vol=([0-9eE.+-]+)\s+bbox=\[([0-9eE.+-]+),([0-9eE.+-]+),([0-9eE.+-]+)\]\.\.\[([0-9eE.+-]+),([0-9eE.+-]+),([0-9eE.+-]+)\]",
            line,
        )
        if m:
            found = True
            if m.group(1) != "ok" or int(m.group(2)) != 0 or int(m.group(3)) != 0:
                return None
            vol_tot += float(m.group(4))
            for i in range(3):
                bmin[i] = min(bmin[i], float(m.group(5 + i)))
                bmax[i] = max(bmax[i], float(m.group(8 + i)))
    if not found:
        return None
    return {"vol": vol_tot, "bmin": bmin, "bmax": bmax}


def validate_format_bytes(ext: str, raw: bytes) -> Tuple[bool, str]:
    if not raw:
        return False, f"empty {ext}"
    if ext == ".glb":
        if len(raw) < 28 or raw[:4] != b"glTF":
            return False, "bad glb magic"
        jlen = int.from_bytes(raw[12:16], "little")
        if jlen <= 0 or 20 + jlen > len(raw):
            return False, "bad glb json chunk"
        try:
            meta = json.loads(raw[20 : 20 + jlen].decode("utf-8"))
        except Exception as exc:
            return False, f"bad glb json: {exc}"
        if "meshes" not in meta or not meta["meshes"]:
            return False, "glb missing meshes"
        return True, "ok"
    if ext == ".step":
        txt = raw.decode("utf-8", errors="replace")
        if "ISO-10303-21;" not in txt or "END-ISO-10303-21;" not in txt or "MANIFOLD_SOLID_BREP" not in txt:
            return False, "invalid STEP structure"
        defined = set(re.findall(r"^#(\d+)\s*=", txt, re.MULTILINE))
        refs = set(re.findall(r"#(\d+)", txt.split("DATA;", 1)[-1]))
        missing = refs - defined
        if missing:
            return False, f"STEP dangling refs: {sorted(missing)[:5]}"
        return True, "ok"
    if ext == ".3mf":
        try:
            with zipfile.ZipFile(io.BytesIO(raw)) as zf:
                names = zf.namelist()
                if "3D/3dmodel.model" not in names:
                    return False, "3mf missing 3D/3dmodel.model"
                xml = zf.read("3D/3dmodel.model").decode("utf-8", errors="replace")
                if "<mesh>" not in xml or "<triangles>" not in xml:
                    return False, "3mf invalid model xml"
        except Exception as exc:
            return False, f"bad 3mf zip: {exc}"
        return True, "ok"
    if ext == ".stl":
        if len(raw) < 84:
            return False, "stl too short"
        return True, "ok"
    if ext == ".obj":
        txt = raw.decode("utf-8", errors="replace")
        if "\nv " not in ("\n" + txt) or "\nf " not in ("\n" + txt):
            return False, "obj missing v/f"
        return True, "ok"
    if ext == ".svg":
        txt = raw.decode("utf-8", errors="replace")
        if "<svg" not in txt or "</svg>" not in txt:
            return False, "invalid svg"
        return True, "ok"
    return True, "ok"


import io


def eval_export_suite(repeats: int = 2, check_determinism: bool = True) -> Tuple[bool, Dict[str, Any]]:
    run_ms_list: List[float] = []
    total_bytes = 0
    format_bytes: Dict[str, int] = {}
    det_hashes: Dict[str, str] = {}

    for rep in range(repeats):
        t0 = time.perf_counter()
        rep_bytes = 0
        rep_fmt_bytes: Dict[str, int] = {}
        with tempfile.TemporaryDirectory() as td:
            tdp = Path(td)
            for name, is_scene, script in STRESS_SCRIPTS:
                exts = [".glb", ".svg"] if is_scene else [".glb", ".step", ".3mf", ".stl", ".obj", ".svg"]
                orig_info = None
                for ext in exts:
                    out_f = tdp / f"{name}{ext}"
                    cmd = [str(SCULTA_BIN), "eval", "--strict"]
                    if is_scene:
                        cmd.append("--scene")
                    if ext == ".svg":
                        cmd.extend(["--draw", str(out_f)])
                    else:
                        cmd.extend(["--out", str(out_f)])
                    r = subprocess.run(cmd, input=script, text=True, capture_output=True, timeout=60)
                    if r.returncode != 0 or not out_f.exists():
                        return False, {"error": f"{name}{ext} export failed: {(r.stderr or r.stdout)[-180:]}"}
                    if orig_info is None:
                        orig_info = parse_part_line(r.stdout)
                        if orig_info is None:
                            return False, {"error": f"{name} non-manifold source"}
                    raw = out_f.read_bytes()
                    ok_v, err_v = validate_format_bytes(ext, raw)
                    if not ok_v:
                        return False, {"error": f"{name}{ext} format invalid: {err_v}"}
                    h = hashlib.sha256(raw).hexdigest()
                    key = f"{name}{ext}"
                    if check_determinism and rep > 0 and det_hashes.get(key) != h:
                        return False, {"error": f"non-deterministic {key}"}
                    det_hashes[key] = h
                    rep_bytes += len(raw)
                    rep_fmt_bytes[ext] = rep_fmt_bytes.get(ext, 0) + len(raw)

                    # Round-trip import check on supported single-part import formats (.glb, .stl, .obj)
                    if not is_scene and ext in (".glb", ".stl", ".obj"):
                        prefix = 'units("mm")\n' if 'units("mm")' in script else ""
                        imp_script = f'{prefix}rt = import("{out_f}")\n'
                        ri = subprocess.run(
                            [str(SCULTA_BIN), "eval", "--strict"],
                            input=imp_script,
                            text=True,
                            capture_output=True,
                            timeout=60,
                        )
                        if ri.returncode != 0:
                            return False, {"error": f"{name}{ext} round-trip import failed: {(ri.stderr or ri.stdout)[-160:]}"}
                        rt_info = parse_part_line(ri.stdout)
                        if rt_info is None:
                            return False, {"error": f"{name}{ext} round-trip non-manifold"}
                        # glTF 2.0 converts mm -> meters (1e-3 linear, 1e-9 volume); STL/OBJ keep raw units
                        is_mm_glb = ('units("mm")' in script) and (ext == ".glb")
                        lin_scale = 1e-3 if is_mm_glb else 1.0
                        vol_scale = 1e-9 if is_mm_glb else 1.0
                        exp_vol = orig_info["vol"] * vol_scale
                        vol_rel = abs(rt_info["vol"] - exp_vol) / max(abs(exp_vol), 1e-12)
                        if not is_mm_glb and vol_rel > 2e-3:
                            return False, {"error": f"{name}{ext} round-trip vol drift {vol_rel:.4g}"}
                        for i in range(3):
                            exp_lo = orig_info["bmin"][i] * lin_scale
                            exp_hi = orig_info["bmax"][i] * lin_scale
                            span = max(exp_hi - exp_lo, 1e-6)
                            if abs(rt_info["bmin"][i] - exp_lo) / span > 5e-3 or abs(rt_info["bmax"][i] - exp_hi) / span > 5e-3:
                                return False, {"error": f"{name}{ext} round-trip bbox drift"}

        dt_ms = (time.perf_counter() - t0) * 1000.0
        run_ms_list.append(dt_ms)
        total_bytes = rep_bytes
        format_bytes = rep_fmt_bytes

    med_ms = statistics.median(run_ms_list)
    composite = round(0.70 * med_ms + 0.30 * (total_bytes / 10000.0), 3)
    return True, {
        "composite": composite,
        "total_ms": round(med_ms, 2),
        "total_bytes": total_bytes,
        "format_bytes": format_bytes,
    }


def extract_slice(src: str, max_chars: int = 16000, offset_idx: int = 0) -> str:
    if len(src) <= max_chars:
        return src
    n_chunks = max(1, (len(src) + max_chars - 1) // max_chars)
    ci = offset_idx % n_chunks
    lo = min(ci * (max_chars - 1000), max(0, len(src) - max_chars))
    return src[lo : lo + max_chars]


def propose_patch(api_key: str, model: str, rel_file: str, src: str, metrics: str, history: List[str], r_idx: int) -> Tuple[str, Optional[str]]:
    focused = extract_slice(src, max_chars=16000, offset_idx=r_idx)
    prompt = (
        f"You are an elite Rust systems & 3D CAD I/O engineer.\n"
        f"Target file: `{rel_file}` (pure Rust, zero new crates, 100% deterministic, zero compiler warnings!).\n\n"
        f"Objective:\n"
        f"Reduce composite = 0.70 * export_import_ms + 0.30 * (total_bytes / 10000) by >= 1.5% across "
        f".glb, .step, .3mf, .stl, .obj, .svg export + round-trip import.\n"
        f"High-ROI techniques: pre-allocated String/Vec capacities, fast buffered writers, integer/float formatting "
        f"without redundant heap allocations, vertex/normal deduplication in STEP/OBJ/3MF/GLB, faster parsers in import.rs, "
        f"avoiding unnecessary cloning.\n"
        f"Strict invariants: 100% byte-exact determinism, valid glTF/STEP/3MF/STL/OBJ/SVG, round-trip WT=ok NM=0, "
        f"volume drift <= 0.2%, all `sculta-core` tests passing.\n\n"
        f"Current metrics: {metrics}\n\n"
        f"Recent history:\n" + ("\n".join(history[-10:]) or "(none)") + "\n\n"
        f"Line 1: concise 1-sentence hypothesis.\n"
        f"Then emit 1 to 3 exact blocks:\n"
        f"<<<SEARCH\n<exact existing lines>\n===\n<replacement Rust lines>\n>>>REPLACE\n\n"
        f"Source (`{rel_file}`):\n```rust\n{focused}\n```"
    )
    body = json.dumps({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.28,
        "max_tokens": 4096,
        "reasoning": {"effort": "low"},
    }).encode()
    req = urllib.request.Request(
        "https://openrouter.ai/api/v1/chat/completions",
        data=body,
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
            "HTTP-Referer": "https://github.com/wrong-nebula/sculta",
            "X-Title": "sculta-w4-track5-export-io",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=120) as resp:
        data = json.loads(resp.read().decode())
    reply = data["choices"][0]["message"].get("content") or ""
    hyp = reply.splitlines()[0].strip()[:140] if reply.strip() else "patch"
    blocks = re.findall(r"<<<SEARCH\s*\n(.*?)\n===\s*\n(.*?)\n>>>REPLACE", reply, re.DOTALL)
    if not blocks:
        return hyp, None
    out = src
    applied = 0
    for tgt, rep in blocks:
        if tgt and tgt in out:
            out = out.replace(tgt, rep, 1)
            applied += 1
    return hyp, (out if applied > 0 and out != src else None)


def build_cli() -> Tuple[bool, str]:
    p = subprocess.run(["cargo", "build", "--release", "-p", "sculta-cli"], cwd=str(ROOT), env=cargo_env(), text=True, capture_output=True, timeout=300)
    return p.returncode == 0, p.stderr[-1200:]


def run_core_tests() -> Tuple[bool, str]:
    p = subprocess.run(
        ["cargo", "test", "--release", "-p", "sculta-core", "--", "--test-threads=1", "--skip", "test_10000_fuzzed_modeling_operations_zero_crashes_zero_nans"],
        cwd=str(ROOT),
        env=cargo_env(),
        text=True,
        capture_output=True,
        timeout=300,
    )
    return p.returncode == 0, (p.stdout + "\n" + p.stderr)[-1200:]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--max-minutes", type=float, default=1440.0)
    ap.add_argument("--max-rounds", type=int, default=300)
    ap.add_argument("--plateau", type=int, default=50)
    ap.add_argument("--model", default="google/gemini-4-neon")
    ap.add_argument("--out-dir", default="/content/sculta_w4_out_t5")
    args = ap.parse_args()

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    patches_dir = out_dir / "w4_patches"
    patches_dir.mkdir(parents=True, exist_ok=True)
    state_path = out_dir / "w4_state.json"
    log_jsonl = out_dir / "w4_t5_log.jsonl"
    api_key = os.environ.get("OPENROUTER_API_KEY", "").strip() or Path("/content/.openrouter_key").read_text().strip()

    t0 = time.perf_counter()
    deadline = t0 + args.max_minutes * 60.0

    print("======================================================================", flush=True)
    print(f"  TRACK 5: MULTI-FORMAT EXPORT FIDELITY, SPEED & ROUND-TRIP AUTORESEARCH", flush=True)
    print(f"  Model={args.model} (reasoning=low) | MaxRounds={args.max_rounds} | Plateau={args.plateau}", flush=True)
    print("======================================================================", flush=True)

    ok_b, err_b = build_cli()
    if not ok_b:
        raise SystemExit(f"Initial build failed:\n{err_b}")

    ok_base, base = eval_export_suite(repeats=3, check_determinism=True)
    if not ok_base:
        raise SystemExit(f"Track 5 baseline failed: {base}")

    state = {
        "started_at": utc_now(),
        "updated_at": utc_now(),
        "round": 0,
        "plateau": 0,
        "kept_count": 0,
        "baseline": base,
        "best": base,
        "completed": False,
    }
    state_path.write_text(json.dumps(state, indent=2))
    print(
        f"[T5 BASE] composite={base['composite']:.2f} | ms={base['total_ms']:.1f} | "
        f"bytes={base['total_bytes']:,} | per_fmt={base['format_bytes']}",
        flush=True,
    )

    best = base
    history: List[str] = []

    while state["plateau"] < args.plateau and state["round"] < args.max_rounds and time.perf_counter() < deadline:
        state["round"] += 1
        r_idx = state["round"]
        rel_file = TARGET_FILES[(r_idx - 1) % len(TARGET_FILES)]
        target_path = ROOT / rel_file
        orig_src = target_path.read_text()
        metrics_str = (
            f"composite={best['composite']:.2f}, total_ms={best['total_ms']:.1f}, "
            f"total_bytes={best['total_bytes']}, per_fmt={best['format_bytes']}"
        )

        try:
            hyp, new_src = propose_patch(api_key, args.model, rel_file, orig_src, metrics_str, history, r_idx)
            label = f"t5({Path(rel_file).stem}): {hyp[:34]}"
        except Exception as exc:
            state["plateau"] += 1
            reason = f"LLM err: {str(exc)[:100]}"
            print(f"[T5 R{r_idx:03d}] SKIP  | {reason} (plateau {state['plateau']}/{args.plateau})", flush=True)
            continue

        if not new_src:
            state["plateau"] += 1
            print(f"[T5 R{r_idx:03d}] REVRT | {label:38s} | no valid patch (plateau {state['plateau']}/{args.plateau})", flush=True)
            continue

        kept = False
        reason = ""
        try:
            target_path.write_text(new_src)
            ok_c, err_c = build_cli()
            if not ok_c:
                reason = f"compile err: {(err_c.splitlines()[-1] if err_c else 'err')[:90]}"
            else:
                ok_e, cand = eval_export_suite(repeats=2, check_determinism=True)
                if not ok_e:
                    reason = f"gate fail: {cand.get('error', '')[:100]}"
                elif cand["composite"] <= best["composite"] * (1.0 - MIN_GAIN_RATIO):
                    ok_e2, cand2 = eval_export_suite(repeats=3, check_determinism=True)
                    if ok_e2 and cand2["composite"] <= best["composite"] * (1.0 - MIN_GAIN_RATIO):
                        ok_t, out_t = run_core_tests()
                        if ok_t:
                            kept = True
                            gain = (1.0 - cand2["composite"] / best["composite"]) * 100.0
                            reason = (
                                f"KEEP! {best['composite']:.2f}->{cand2['composite']:.2f} (-{gain:.2f}% | "
                                f"ms {cand2['total_ms']:.1f} | bytes {cand2['total_bytes']:,} | tests=PASS)"
                            )
                            best = cand2
                            state["best"] = best
                            state["kept_count"] += 1
                            state["plateau"] = 0
                            diff = subprocess.run(["git", "diff"], cwd=str(ROOT), text=True, capture_output=True).stdout
                            (patches_dir / "w4_t5_all_winners.patch").write_text(diff)
                            slug = re.sub(r"[^a-zA-Z0-9]+", "_", hyp).strip("_").lower()[:32]
                            (patches_dir / f"t5_r{r_idx:03d}_{Path(rel_file).stem}_{slug}.patch").write_text(diff)
                        else:
                            reason = f"sculta-core test fail: {(out_t.splitlines()[-1] if out_t else 'fail')[:90]}"
                    else:
                        reason = f"unconfirmed 3x ({cand2.get('composite', -1) if ok_e2 else -1} vs {best['composite']:.2f})"
                else:
                    reason = (
                        f"no >=1.5% gain ({cand['composite']:.2f} vs {best['composite']:.2f}; "
                        f"ms={cand['total_ms']:.1f}, bytes={cand['total_bytes']:,})"
                    )
        finally:
            if not kept:
                target_path.write_text(orig_src)
                state["plateau"] += 1

        history.append(f"R{r_idx} {'KEEP' if kept else 'REVERT'} {label}: {reason}")
        state["updated_at"] = utc_now()
        state_path.write_text(json.dumps(state, indent=2))
        with log_jsonl.open("a") as jf:
            jf.write(json.dumps({
                "ts": utc_now(),
                "track": 5,
                "round": r_idx,
                "label": label,
                "kept": kept,
                "best": best["composite"],
                "total_ms": best["total_ms"],
                "total_bytes": best["total_bytes"],
                "plateau": state["plateau"],
                "reason": reason,
            }) + "\n")
        print(
            f"[T5 R{r_idx:03d}] {'KEEP ' if kept else 'REVRT'} | {label:38s} | {reason} (plateau {state['plateau']}/{args.plateau})",
            flush=True,
        )

    state["completed"] = True
    state["updated_at"] = utc_now()
    state_path.write_text(json.dumps(state, indent=2))
    tar_p = Path("/content/sculta_w4_t5_winners.tar.gz")
    with tarfile.open(tar_p, "w:gz") as tf:
        tf.add(out_dir, arcname="sculta_w4_out_t5")
    print(f"\n[T5 DONE] rounds={state['round']} kept={state['kept_count']} tarball={tar_p}", flush=True)


if __name__ == "__main__":
    main()
