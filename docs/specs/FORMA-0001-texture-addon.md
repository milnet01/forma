<!-- ants-spec-format: 1 -->
# FORMA-0001 — Add an opt-in texture add-on crate

**Status:** built (2026-12-07).
**Kind:** implement.
**Source:** ROADMAP FORMA-0001 (user, 2026-12-07; needs gathered from the RetroDB, Vestige, UT Ants and DOOM Ants sessions the same day).

Layman: Sculta models can carry real textures — pictures, labels, see-through cut-outs and surface detail — and agents can see a textured preview from any camera position.

## 1. Goal

A new opt-in binary, `sculta-texture`, runs a Sculta-Pipe script and writes a
`.glb` whose materials carry image textures, together with an optional
textured preview PNG. It runs as a CLI and as an MCP server. It applies
pictures the caller supplies: base colour, normal, occlusion-roughness-metallic
(ORM) and emissive maps, with tiling at a real-world size and alpha cut-outs
(`MASK`). It also places small label decals and renders a perspective preview
from a named camera. The upstream core crates (`sculta-core`, `sculta-lang`,
`sculta-cli`, `sculta-mcp`) do not change, and the default build gains
0 bytes.

## 2. Problem

1. **Core cannot carry a texture.** `sculta_core::mesh::Material` has no
   texture fields, and `sculta_core::export::build_gltf_material` writes
   factors (`baseColorFactor`, `metallicFactor`, `roughnessFactor`,
   `emissiveFactor`), `alphaMode` `BLEND` when alpha is below 1,
   `doubleSided` and `KHR_materials_*` extensions, but no texture slot. The
   exporter writes no `images`, `textures` or `samplers`, and never writes
   `MASK`.
2. **Core has no extension point for an add-on.** The Sculta-Pipe op list is
   the closed constant `PIPE_OP_NAMES` in `crates/sculta-lang/src/pipeline.rs`.
   The existing add-on, `sculta-print`, is its own binary. It calls
   `sculta_lang::eval_script` as a library and post-processes the result.
3. **UVs do not survive modelling.** UVs are per corner on
   `sculta_core::mesh::Face::uvs`. They are kept through transforms and
   `mat`, and dropped by `cut`, `bevel` and `subsurf`. Measured
   2026-12-07: `box | unwrap() | cut(cyl(...))` exports no `TEXCOORD_0`,
   while `box | cut(cyl(...)) | unwrap()` does. Texture coordinates must
   therefore be made after modelling ends.
4. **The core preview cannot show a texture.** `sculta_core::render` shades
   each face from its material colour, through the orthographic
   `OrthoCam`. RetroDB checks each model against reference photos taken
   from a known position, which needs a perspective camera.
5. **CONTRIBUTING.md rule 4** puts domain pipelines in opt-in crates excluded
   from `default-members`, and keeps map baking and full PBR rendering out of
   core.

## 3. Scope decisions (agreed with the user)

- **An add-on we build, not a change to upstream core** (user, 2026-12-07).
- **This spec covers phase 1 (apply supplied pictures) and phase 2 (textured
  perspective preview). Phase 3, generating textures (brick, wood, printed
  text), is deferred** (user, 2026-12-07). The projects already make their
  pictures, with picture-drawing scripts or free texture downloads.
- Installed from the fork's `ants-integration` branch, with file access
  limited to the project in use (user, 2026-12-07). INV-6 carries the limit.

## 4. Design

### 4.1 Crate and binary

```text
crates/sculta-texture/
  Cargo.toml        [[bin]] name = "sculta-texture"; deps: sculta-core, sculta-lang (path),
                    serde, serde_json, png, zune-jpeg
  src/lib.rs        library root: the modules below, used by main.rs and the tests
  src/main.rs       CLI: eval | spec | --mcp
  src/pipeline.rs   one call end to end; every check runs before the first write
  src/texset.rs     texture-set JSON: parse and validate
  src/project.rs    UV projection: box, cylinder, keep
  src/glb.rs        GLB container read and patch: images, samplers, textures,
                    material fields, TANGENT accessors, decal nodes
  src/sniff.rs      PNG and JPEG signature and size check (no decode)
  src/roots.rs      --root confinement for every read and write
  src/render.rs     textured perspective rasteriser (phase 2)
  src/mcp.rs        stdio JSON-RPC server, one tool
```

The workspace `Cargo.toml` lists `crates/sculta-texture` in `members` and
not in `default-members`, matching `sculta-print`. Plain `cargo build` does
not build it.

### 4.2 Pipeline

```text
script ─► sculta_lang::eval_script ─► Scene (strict by default)
        ─► without --scene: last part: get_part ─► UV projection ─► set_part
              ─► export_part_glb_bytes
        ─► with --scene: each distinct mesh of placed_nodes() ─► UV projection
              ─► export::write_scene_glb_bytes_with_options (default options, Y-up)
        ─► glb.rs patch: embed images, add samplers/textures, set material
           texture slots, alphaMode MASK, TANGENT, decal nodes
        ─► write .glb ; optionally render.rs ─► .png
```

UVs are written to `Face::uvs` before core export, so core writes
`TEXCOORD_0` itself. Everything core cannot express (images, texture slots,
`MASK`, tangents, decals) is added afterwards, in the glTF JSON and binary
chunk.

Without `--scene`, the add-on reads `last_part_name()` before the loop and
exports that part by name: `set_part` makes the part it writes the
last-modified one. With `--scene`, each mesh is projected once and core's
scene writer exports the result, so instances sharing a prototype share its
new UVs.

### 4.3 Texture set (the contract callers write)

```json
{
  "materials": {
    "<material name>": {
      "base":     "path.png|jpg",
      "normal":   "path.png",
      "orm":      "path.png",
      "emissive": "path.png",
      "project":  "box | cylinder | keep",
      "tile":     0.5,
      "axis":     "z",
      "alpha":    { "mode": "mask", "cutoff": 0.5 }
    }
  },
  "decals": [
    { "name": "logo", "image": "logo.png", "at": [x, y, z],
      "normal": [0, -1, 0], "up": [0, 0, 1], "size": [w, h],
      "lift": 0.0002, "cutoff": 0.5 }
  ]
}
```

- **Keys** are material names as set by `mat("name", ...)`. Every key must
  name a material present in the exported glTF, otherwise the call fails
  (INV-7). Without `--scene` only the last-modified part is exported. Core
  writes no glTF material for a part never given a `mat()`, so such faces
  need a `mat()` before they can be textured.
- **Every map is optional.** `base` goes to `baseColorTexture`, `normal` to
  `normalTexture`, `orm` to `occlusionTexture` and
  `metallicRoughnessTexture` (same image, glTF channel layout: R occlusion,
  G roughness, B metallic), and `emissive` to `emissiveTexture`. The
  patch adds the slots to core's material objects and keeps every key core
  wrote, so glTF multiplies the existing factors with the maps. Where an
  `emissive` map is given and core wrote no `emissiveFactor`, the patch
  sets it to [1, 1, 1]. `mat()` without `color` gives the factor
  (0.78, 0.80, 0.84), which tints a `base` map; `color=(1,1,1)` keeps the
  picture's own colours.
- **Paths.** A relative image path resolves against the texture-set file's
  folder (CLI) or the server's working directory (MCP).
- **`project`** defaults to `box`, and `tile` (default 1.0) is the size of
  one picture repeat, in the scene's model unit (`Scene::unit`).
  - `box`: each face takes the axis nearest its normal. With (x, y, z) the
    model coordinates divided by `tile`, ±X faces get u = ±y, v = z; ±Y
    faces get u = ∓x, v = z; ±Z faces get u = x, v = y. Walls keep v
    upward, as `contribute/forma-ue.md` §4.2 does. Core's glTF export
    then writes 1 − v, in every mode, because glTF puts v = 0 at the top
    of a picture; spans are unchanged.
  - `cylinder`: around `axis` (default `z`, through the part's bounding-box
    centre). u is the angle around the axis in radians times the
    vertex's distance from the axis, divided by `tile`; v is height divided
    by `tile`. Faces whose normal is within 45° of the axis are projected flat,
    as `box` would. A face that straddles the seam has its u values made
    continuous.
  - `keep`: use the UVs the script made (`| unwrap()` as the last op). Any
    face of that material without UVs fails the call, and the message names
    the material and says to make `unwrap()` the last op.
- **`alpha.mode`** `mask` writes `alphaMode: "MASK"` and `alphaCutoff`
  (default 0.5), replacing any `BLEND` core wrote for that material.
- **Decals** are single-sided rectangles. Each is centred at `at` and offset
  `lift` along `normal` (default 0.0002 m, converted to the scene unit), with
  `size` [w, h] and `up` fixing rotation. `at`, `normal`, `up`, `size` and
  `lift` are in model units, Z-up, like the camera; `glb.rs` converts them
  to the export frame (metres, Y-up) as core converts `POSITION`. Each is
  written as its own glTF node, mesh and
  material, named `decal_<name>`, with UVs spanning 0..1, `alphaMode: "MASK"`
  and `CLAMP_TO_EDGE` sampling. Decals are added to the glTF only. They never
  enter the `Scene`, so strict watertight checks do not apply to them (§8).
- **Samplers.** Material maps use `REPEAT` and decals use `CLAMP_TO_EDGE`.
  Both use `LINEAR_MIPMAP_LINEAR` minification and `LINEAR` magnification.
- **Images are embedded byte for byte.** Each file is checked as PNG or JPEG
  by signature, then stored in the binary chunk as a `bufferView` with its
  `mimeType`. A path used twice is stored once.
- **Tangents.** When a material has a `normal` map, a `TANGENT` accessor
  (VEC4, w = ±1) is added to that material's primitives. It is computed
  per vertex from position, normal and `TEXCOORD_0`, then Gram-Schmidt
  orthogonalised against the normal.

### 4.4 CLI

```text
sculta-texture eval [--scene] [--unit U] [--strict|--no-strict] --textures set.json
                   --out model.glb [--render preview.png] [--camera CAM] [--size PX]
                   [--root DIR]... [file|-]
sculta-texture spec            # one-screen reference, ≤ 400 o200k tokens
sculta-texture --mcp [--root DIR]...
```

`--out` must end in `.glb`. Other formats cannot carry textures, so the error
message points to core `sculta`. `CAM` is a preset (`iso`, `front`, `back`,
`left`, `right`, `top`, auto-framed in perspective) or the JSON
`{"eye":[x,y,z],"target":[x,y,z],"fov":40,"up":[0,0,1]}`, in model units,
Z-up, as Sculta scripts use. `--size` defaults to 768 and is clamped to
16..4096.

Exit codes follow core `sculta`: 0 success, 1 script, I/O or texture error,
2 usage, 3 strict check failed.

### 4.5 MCP

One tool, `texture_eval`, with arguments `{code, textures, out[], scene?,
strict?, unit?, camera?, size?}`. Here `textures` is the §4.3 object inline,
and a `.png` in `out` requests the preview, which is also returned as inline
image content. The reply text has core's observation for the scene, then one
line per material and decal. The server is stateless: each call carries the
whole script. `tools/list` stays at or below 400 o200k tokens (INV-11).

### 4.6 Preview renderer (phase 2)

- A software rasteriser with a perspective camera and a z-buffer. Output is
  deterministic for the same inputs.
- PNG and JPEG are decoded only here, through the `png` and `zune-jpeg`
  crates.
- `base` is sampled bilinearly in linear space, using each sampler's wrap
  mode. `MASK` discards texels below the cutoff. `emissive` adds light.
- Lighting is glTF's metal and roughness model (GGX) under a key light, a
  fill light and a painted studio surrounding, then a filmic tone curve. The
  `normal` and `orm` maps and the metallic, roughness, index-of-refraction
  and emissive-strength factors all apply. Occlusion darkens the
  surroundings' light only. There are no cast shadows.
- Untextured materials draw in their factor colour.
- Output is an 8-bit RGB PNG.

### 4.7 Limits

| Limit | Value |
|---|---|
| One image file | 32 MiB |
| All images in one call | 256 MiB |
| Decoded image (preview only) | 8192 × 8192 |
| Decals per call | 256 |
| Preview size | 16..4096 px |

## 5. Invariants

- **INV-1** — Building the add-on changes nothing in the default build. The
  workspace default members stay exactly the four upstream crates, and the
  change touches no file under `crates/` outside `crates/sculta-texture/`.
  *Test:* `cargo metadata --no-deps --format-version 1`, workspace default
  members by crate name → `['sculta-cli', 'sculta-core', 'sculta-lang', 'sculta-mcp']`;
  and, on the add-on's branch cut from `ants-integration`,
  `git diff --stat ants-integration...HEAD -- crates ':!crates/sculta-texture'`
  → (no output); and `git diff ants-integration...HEAD -- Cargo.lock` adds
  packages only, changing no existing `version` line.
  *Breaks when:* the crate is added to `default-members`, a core file is
  edited to make the add-on work, or a new dependency moves a version core
  locks.

- **INV-2** — Each map given for a material appears on every glTF material of
  that name, in its slot, pointing at an image whose bytes equal the input
  file's.
  *Test:* `crates/sculta-texture/tests/glb_maps.rs` builds `a = box(1,1,1) |
  mat("stone")` with all four maps from fixture PNGs. It parses the output
  GLB and compares the four slots and the four `bufferView` byte ranges with
  the fixture files, and asserts `emissiveFactor` [1, 1, 1]. It isolates the slot wiring: with one slot left
  unwritten, that slot's comparison fails while the others pass.
  *Breaks when:* a map is written to the wrong slot, the image is re-encoded,
  or a same-named material made by dedup is skipped.

- **INV-3** — `alpha.mode: "mask"` gives that material `alphaMode: "MASK"`
  with the given `alphaCutoff`, even where core wrote `BLEND`.
  *Test:* `crates/sculta-texture/tests/glb_maps.rs` uses
  `mat("leaf", alpha=0.5)` (core writes `BLEND`) with mask and cutoff 0.3,
  and asserts `"MASK"` and `0.3`. Only the patch step can turn `BLEND` into
  `MASK`, so this fixture isolates it.
  *Breaks when:* the patch adds `MASK` only to materials that had no
  `alphaMode`.

- **INV-4** — Box and cylinder UVs are to real-world scale in the scene unit.
  A face spanning L model units along a projected axis spans L / `tile` in u
  or v.
  *Test:* `crates/sculta-texture/tests/projection.rs` uses `units("mm")`,
  `a = box(1000, 500, 100) | mat("w")` and `tile` 250. It asserts the top
  face's u span is 4.0 and v span is 2.0. A cylinder of radius 159.155 mm
  (circumference 1000 mm) with `tile` 250 must span u 4.0 ± 0.001 around. The mm unit
  isolates scaling: a projection using metres or the exported Y-up
  coordinates gives 0.004 or swapped spans.
  *Breaks when:* `tile` is read in metres while the scene is in mm, or
  projection runs on exported Y-up coordinates.

- **INV-5** — Texturing never changes geometry. The output's triangle count
  and per-part bounding boxes equal core's export of the same script with no
  texture set.
  *Test:* `crates/sculta-texture/tests/geometry.rs` exports four fixtures
  (box with cut, bevelled box, subsurf, two-part `--scene`) both ways. It
  compares the total triangle count and each part's world-space bounds
  (`POSITION` min/max with its node transform), ignoring decal nodes. Core's
  mesh de-duplication hashes UVs, so the mesh lists may differ.
  *Breaks when:* `set_part` with new UVs triggers re-welding or winding flips
  that change triangles, or the patch rewrites index buffers.

- **INV-6** — With one or more `--root` folders, every image read and every
  output write must resolve, after following symlinks on the nearest existing
  ancestor and collapsing `..`, inside a root. Otherwise the call is refused
  before anything is written. The script file and the texture-set file count as image reads. The
  script's own `load()` reads are limited through core's
  `Scene::set_fs_import_roots` to the same roots. An empty `--root` or one that
  is not an existing folder is a usage error (exit 2). Without `--root` there
  is no limit, matching core `sculta-mcp`.
  *Test:* `crates/sculta-texture/tests/roots.rs` covers `../x.png`, an absolute
  path outside the root and a symlink pointing out, for both a texture path
  and an `out` path, and a script `load("../x.obj")`. A mixed request with one good and one bad `out` leaves
  no file. The mixed-request fixture isolates the "before anything is
  written" half: a per-path check would leave the good file behind.
  *Breaks when:* paths are checked lexically only, or checked one by one
  while writing.

- **INV-7** — A texture set naming a material the export does not have, or a
  `keep` material with faces lacking UVs, fails the call with exit 1. The
  message names the bad key and lists the exported material names, and no file
  is written.
  *Test:* `crates/sculta-texture/tests/errors.rs` uses key `"stoen"` against
  `mat("stone")` and asserts exit 1, both names in the message, and no
  output file.
  *Breaks when:* unknown keys are skipped silently, which hands back an
  untextured model that looks like success.

- **INV-8** — Only PNG and JPEG are embedded, identified by signature, not by
  file extension. Files over the §4.7 limits are refused.
  *Test:* `crates/sculta-texture/tests/errors.rs` uses a GIF renamed
  `x.png`, and a 33 MiB file of PNG signature plus padding. Both are refused
  with the reason named.
  *Breaks when:* the check trusts the extension, or the size limit is not
  checked.

- **INV-9** — The same script, texture set and image files give a
  byte-identical `.glb` and `.png`.
  *Test:* `crates/sculta-texture/tests/determinism.rs` runs the INV-2 fixture
  plus two decals twice, with `--render`, and compares both files' bytes. The fixture uses only `box` and
  `cyl`, so core's own nondeterminism (upstream issue #282, `shell` on a
  cone) cannot cause a failure. A failure can only come from this crate,
  for example map iteration order or a timestamp.
  *Breaks when:* images, samplers or decals are emitted in `HashMap` order.

- **INV-10** — With a normal map, every primitive of that material has a
  `TANGENT` accessor with the same count as `POSITION`. Every tangent's
  xyz is unit length within 1e-3 and orthogonal to its normal within 1e-3,
  and w is ±1.
  *Test:* `crates/sculta-texture/tests/glb_maps.rs` checks the INV-2 fixture's
  accessors numerically.
  *Breaks when:* tangents are written per face instead of per welded vertex,
  or not orthogonalised.

- **INV-11** — The MCP `tools/list` result is at most 400 o200k tokens, as
  compact JSON.
  *Test:* `tests/e2e/test_texture_mcp.py` counts with `count_o200k_tokens`
  from `tests/e2e/helpers.py`.
  *Breaks when:* the tool description grows past the budget.

- **INV-12** — The preview uses a true perspective camera, samples textures
  with `MASK`, and lights by the `normal` and `orm` maps.
  *Test:* `crates/sculta-texture/tests/render.rs` renders a 1 × 1 × 1 cube
  at 512 px with `eye` [6,0,0], `target` the origin and `fov` 40 (vertical).
  The near face is 5.5 units from the eye, so its rendered width must be
  512 / (2 · 5.5 · tan 20°) ≈ 128 px, ±2 px. A red and blue 2 × 2 checker `base` must give both colours in the
  image. An `orm` map must give the pixel that equal factors give, and a
  `normal` map leaning up or right must be lighter than one leaning down or
  left on each side of the cube. A mask decal over a half-transparent image must leave the cube
  colour visible in the transparent half. With an orthographic projection
  the width would not depend on distance, so the distance term isolates
  perspective.
  *Breaks when:* the renderer reuses core's `OrthoCam`, or ignores the
  sampler or the cutoff.

## 6. Failure modes

| Assumption broken | Behaviour |
|---|---|
| Script fails, or strict check fails | Core's error text and exit code (1 or 3); no texture work, nothing written |
| Image unreadable, wrong format, over limit | Exit 1 naming the file and reason; nothing written (checks run before any write) |
| Unknown material key, or `keep` without UVs | Exit 1 per INV-7 |
| A decal's `normal` is parallel to `up` | Exit 1 naming the decal; `up` must not be parallel to `normal` |
| A projected face is degenerate (zero area) | Gets UV (0,0) at every corner; reported in the material's reply line |
| Core GLB layout changes upstream (chunk order, accessor layout) | `glb.rs` reads the container generically (JSON chunk then BIN chunk, by type) and fails loudly on an unknown layout. The INV-2 and INV-5 tests catch it at the next merge of upstream into `ants-integration` |
| A viewer ignores `TANGENT` and computes its own | Correct for viewers following glTF 2.0; the normal map still applies |
| Fine `MASK` print breaks into dots at a distance (RetroDB) | A viewer mip-mapping issue; not fixed here (§9) |

## 7. Tests

- `crates/sculta-texture/tests/*.rs` are cargo integration tests, run with
  `cargo test -p sculta-texture`. They use small fixture PNGs and JPEGs under
  `crates/sculta-texture/tests/fixtures/` (under 64 KiB in total).
- `tests/e2e/test_texture_mcp.py` follows the existing `tests/e2e` pattern.
- Each test is first run against a stub that writes core's plain GLB, and
  must fail there. INV-1, INV-5, INV-9 and INV-11 are the exceptions: INV-1
  checks the branch itself, core's plain GLB already keeps core's geometry
  and is deterministic, and INV-11 measures the tool list, not the GLB.
- The local gate (FORMA-0003) and the fork's CI add `-p sculta-texture` to the
  test command.

## 8. Alternatives considered (and rejected)

- **Add texture fields to core `Material` and `mat()`.** This is the
  cleanest for users, but it changes upstream core and grows the core binary
  and the MCP token budget, against CONTRIBUTING.md rules 1, 2 and 4. The
  user chose an add-on.
- **Extra Sculta-Pipe statements (`texture(...)`) parsed by the add-on before
  core sees the script.** This needs a second parser that tracks core's
  grammar, and breaks silently when upstream changes it. A JSON texture set
  is independent of the grammar, and agents write JSON reliably.
- **Post-process a finished `.glb` only, with no `Scene` access.** This
  cannot add UVs, because core writes none unless `unwrap()` ran, and
  `unwrap()` is lost after any cut. Running `eval_script` in-process, as
  `sculta-print` does, gives the faces before export.
- **Decals as thin watertight boxes inside the `Scene`.** Their side faces
  would show the picture smeared, and the box would sit in strict checks and
  the contact lint as a separate part. Single-sided quads in the glTF only
  are what game engines expect for decals.
- **Decode and re-encode images for export.** This is slower, adds
  generation loss, and needs decoders in the export path. Byte-for-byte
  embedding needs only a signature check.
- **Stateful MCP like core `sculta-mcp`.** It would save resending the
  script, but texture iteration usually reruns the whole model anyway.
  Stateless is simpler to make safe (INV-6) and deterministic (INV-9).

## 9. Out of scope

- Generating textures: brick, stone, wood, noise, printed text labels
  (phase 3) — deferred; not yet queued.
- A second UV set (lightmaps), LOD export and collision hulls (Vestige, UT
  Ants) — planned upstream in `contribute/forma-ue.md`; not queued here.
- Rigging and animation (UT Ants weapons) — out of Sculta's scope per
  CONTRIBUTING.md rule 4.
- Palettised textures and UT99 `.3d`/`.t3d` export (UT MonsterHunt) — no
  current need.
- Importing textured `.glb` or `.obj` files: core import drops UVs and
  textures — deferred; not yet queued.
- Mip-map aliasing of fine `MASK` print in viewers (RetroDB) — a viewer
  concern.
- Offering the add-on upstream — a later decision for the user, by an
  upstream issue first, as CONTRIBUTING.md asks for a new crate.

## 10. What checks this

| Rule | What catches a breach |
|------|----------------------|
| INV-1 | `cargo metadata` and `git diff` commands in INV-1's clause, run by hand before each upstream merge |
| INV-2, INV-3, INV-10 | `crates/sculta-texture/tests/glb_maps.rs` |
| INV-4 | `crates/sculta-texture/tests/projection.rs` |
| INV-5 | `crates/sculta-texture/tests/geometry.rs` |
| INV-6 | `crates/sculta-texture/tests/roots.rs` |
| INV-7, INV-8 | `crates/sculta-texture/tests/errors.rs` |
| INV-9 | `crates/sculta-texture/tests/determinism.rs` |
| INV-11 | `tests/e2e/test_texture_mcp.py` |
| INV-12 | `crates/sculta-texture/tests/render.rs` |
| Tests run on every push | **nothing** until the local gate exists; tracked by FORMA-0003 |

## 11. Cross-doc impact

- `crates/sculta-texture/README.md` (new): usage, texture-set reference and
  MCP setup.
- `docs/fork/ROADMAP.md`: FORMA-0001 status, through `roadmap_log`.
- No upstream document changes. `README.md`, `AGENTS.md`, `SKILL.md` and
  `llms.txt` describe core only.

## 12. Cold-eyes loop log

Rows live in `../reviews/FORMA-0001-texture-addon-loop-log.md`.

## 13. Resource cost

- **New dependencies, add-on only:** `png` and `zune-jpeg`, both pure Rust.
  Core's dependency set is unchanged (INV-1).
- **Memory:** images are held once, even when shared, within the §4.7
  limits. A preview decodes each used image once, up to 8192² (256 MiB
  RGBA) per image; nothing caps the decoded total.
- **No persistent state.** The MCP server keeps nothing between calls.

## 14. Open questions

- Answered (Vestige, 2026-12-07): Vestige uses `TANGENT` when present and
  computes its own only when it is missing. Tangents stay as §4.3 says.
- Answered (DOOM Ants, 2026-12-07): its engine loads its own `.dmdl`
  format, with textures as PNGs listed in a materials table, and turned
  down glTF on purpose. A `.glb` to `.dmdl` converter would be a
  separate item; none is queued.
