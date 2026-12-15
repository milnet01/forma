# How to work with units and process existing meshes

Use this guide to author dimensionally accurate parts in millimeters or imperial units and to import, normalize, bisect, heal, or decimate existing 3D meshes.

## Declare model units inside your script (portable across all surfaces)

Sculta geometry is unitless internally (`1.0` equals one model unit, defaulting to meters). Add `units("mm")` (or `m`, `cm`, `um`, `in`, `ft`) at the top of your `Sculta-Pipe` script so the exact same script behaves identically across the native CLI, `sculta` WASM CLI, MCP server, JS/TS/Edge API, and `sculta-server`:

```text
units("mm")
enclosure = box(100, 60, 25, z0=0)
  | bevel(vertical, 4)
  | shell(2.4, open_top=true)
```

You can also set the starting unit from outside the script via `--unit` on both CLIs (`sculta` and `sculta`), `{ unit: "mm" }` in the JS/TS API, or `"unit": "mm"` in `sculta-server` (`POST /v1/eval`):

```bash
sculta eval --unit mm --out enclosure.3mf enclosure.sculta
npx sculta-3d eval --unit mm --out enclosure.3mf enclosure.sculta
```

## Verify how each exporter handles your declared unit

- `.3mf`: embeds `model/@unit` (`millimeter`, `meter`, `centimeter`, `micron`, `inch`, or `foot`) so slicers open the part at true physical scale.
- `.step`: declares the model length unit inside the STEP AP214 header.
- `.glb`: automatically scales vertex positions by `unit.meters_per_unit()` because the glTF 2.0 specification requires meters (and converts Z-up to glTF Y-up).
- `.svg`: labels orthographic dimension callouts, size, and volume with your declared unit symbol (`mm`, `in`, `m`, etc.).
- `.stl` and `.obj`: have no standard unit metadata field and are written in raw model units.

## Import, normalize, and decimate an existing mesh

Load an existing `.glb`, `.obj`, or `.stl` mesh with `load(...)`, inspect its invariants, and chain standard modeling or mesh-processing operators:

```text
part = load("scan.obj")
  | remesh(voxel_size=0.05)
  | decimate(ratio=0.5)
  | smooth(angle=35, weighted=true)
  | align_z0(0)
```

Evaluate and export with the CLI:

```bash
sculta eval --strict --out clean.glb --render preview.png cleanup.sculta
```

### Operator checklist for dirty or high-poly meshes

- **Give an open sheet or shell real wall thickness**: run `solidify(0.1)` to turn an open surface into a closed solid (`WT=ok NM=0 B=0`).
- **Heal open holes or multi-shell scans with interior volume**: run `remesh(voxel_size=0.08)` (pure-Rust Surface Nets voxel remesh) to produce a watertight solid before downstream booleans. Zero-thickness flat sheets need `solidify(t)` first.
- **Cut a flat base or split a closed model in half**: run `bisect(normal=(0, 0, 1), offset=0.0, clear_inner=false)` to slice a solid with a watertight planar cap. If an existing opening survives the cut, the clipped mesh stays uncapped. Use `--no-strict` to inspect open surfaces.
- **Reduce triangle count for real-time engines**: run `decimate(ratio=0.5)` or `decimate(faces=2000)` (Link-Condition QEM reduction that preserves `WT=ok NM=0`).
- **Generate clean UVs and shading normals**: run `unwrap(angle=45, margin=0.01)` followed by `smooth(angle=35, weighted=true)`.

## Strict mode and open-mesh limits

The CLI defaults to `--strict`, which rejects open meshes (boundary edges `B > 0`), non-manifold edges, inverted winding, or self-intersections with exit code `3` and rolls back the scene. Passing `--no-strict` relaxes that gate so you can inspect, transform, or export open meshes, while solid modeling operations still expect closed, consistently wound operands.

Create a tiny open-top cube (`open_box.obj`, 5 quad faces with 4 open boundary edges at `z = 1`):

```text
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
v 0 0 1
v 1 0 1
v 1 1 1
v 0 1 1
f 1 4 3 2
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4 1 5 8
```

Evaluating under default `--strict` fails with exit code `3`:

```bash
printf 'cup = load("open_box.obj")\n' | sculta eval --strict -
# ERR: line 1: invariant violation on 'cup': non-manifold result (WT=false, CW=true, NM=0, NMV=0, B=4, NaN=0); at (0.500, 0.500, 1.000) [4 bad edges, coplanar at z=1.000]. The imported surface is open. Use | solidify(t) to give it thickness (auto-rolled back)
# exit code: 3
```

Evaluating with `--no-strict` exits `0`, prints the open-mesh warning, and still writes `.glb`/`.obj`/`.stl`/`.png`/`.svg` outputs:

```bash
printf 'cup = load("open_box.obj")\n' | sculta eval --no-strict --out open_box.glb --render open_box.png -
# ERR [0.77ms] parts=1
# - cup: V=8 F=5 WT=BAD NM=0 B=4 g=0 vol=0.833 bbox=[0.00,0.00,0.00]..[1.00,1.00,1.00] size=[1.00,1.00,1.00]
#   tags: imported(5)
# diff: +cup (vol=0.833)
# WARN: part 'cup' invalid solid (WT=false CW=true NM=0 B=4 vol=8.333e-1) at (0.500, 0.500, 1.000) [4 bad edges, coplanar at z=1.000]. The imported surface is open. Use | solidify(t) to give it thickness
# exit code: 0
```

In the part summary, `B` counts open edges and `NM` counts non-manifold edges.
If you see `WT=BAD NM=0 B=0`, check the next fields. `NMV` counts non-manifold vertices,
`CW=BAD` flags inconsistent face winding, and `NaN` counts vertices with non-finite coordinates.
These extra fields appear only when the corresponding check fails.

If you want to continue in `--strict` mode, close the open shell inside the same pipeline before assigning it:

```bash
printf 'cup = load("open_box.obj") | solidify(0.1)\n' | sculta eval --strict -
# OK [1.80ms] parts=1
# - cup: V=16 F=14 WT=ok NM=0 B=0 g=0 vol=0.424 ...
```

| Workflow step | Open mesh (`B > 0`) | Requirement / notes |
| --- | --- | --- |
| `sculta inspect file.obj\|stl\|glb` | Supported | Always exits `0` and reports `WT=BAD`, boundary edge count `B=`, and planar features. A `.glb` with several visual nodes is welded node by node and gets one line per visual node (`parts` in `--json`), so parts that only touch are not reported as one non-manifold mesh. |
| `load(...)` with `--no-strict` | Supported | Loads the mesh, logs `WARN: ... invalid solid`, and allows transforms (`move`, `rot`, `scale`, `align`), `mat`/`smooth`/`unwrap`, and `.glb`/`.obj`/`.stl`/`.png`/`.svg` export. |
| `load(...) \| solidify(t)` or `\| remesh(voxel_size=...)` | Supported (heals into a solid) | Produces a closed `WT=ok NM=0 B=0` solid that passes `--strict` (`remesh` requires enclosed 3D volume; use `solidify` on flat sheets). |
| Default `sculta eval --strict` | Rejected (exit `3`) | Enforces `WT=ok NM=0 B=0`, consistent winding, positive volume, and no self-intersections. |
| Booleans (`add`, `cut`, `intersect`), `shell`, `bevel` | Requires closed solid | Inside/outside classification assumes watertight, consistently wound solids; under `--no-strict` open operands produce unclosed boundaries (`WT=BAD`). |
| `bisect` capping | Closed retained loop required | Caps cleanly only where the cut plane intersects closed loops; slicing across open borders leaves open edges. |
| Watertight CAD / slicer export (`.step`, `.3mf`) | Closed solid recommended | `--no-strict` writes raw faces, but downstream CAD kernels and 3D-printing slicers expect closed `WT=ok` solids. |

## Normalize assets over HTTP without writing a script

If you run `sculta-server`, use `POST /v1/process` to perform Y-up to Z-up conversion (`"yup": true`), uniform or per-axis scaling (`"scale": 0.001` or `"scale": [sx, sy, sz]`), resting on `z = 0` (`"center_z0": true`), and QEM decimation (`"decimate"` and/or `"target_faces"`) in a single request. See [How to deploy Sculta](deploy-http-server.md).

## Related references

- [Reference: Language, units, and formats](../reference/language-and-formats.md)
- [Reference: CLI (sculta and sculta)](../reference/cli.md)
