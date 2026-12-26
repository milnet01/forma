<!-- ants-roadmap-format: 1 -->
<!-- Generated from the Ants Terminal roadmap store. Edit it with roadmap_log; hand edits are discarded by the next write. -->
<!-- ants-roadmap-id-high-water: FORMA=131 -->
# Forma (fork) — Roadmap

Work on the milnet01/forma fork only. The author's roadmap is the root `ROADMAP.md`.

## FP01 — Texture add-on and first fixes

- ✅ [FORMA-0001] **Texture add-on crate for Forma.**
  Opt-in workspace crate, excluded from default-members, so upstream
  core keeps 0 bytes and 0 tokens (CONTRIBUTING.md rule 4). Covers image
  textures (baseColorTexture), alpha MASK, tiling PBR maps (normal,
  roughness/ORM, emissive) and small label decals, exported in .glb.
  Needs from RetroDB, Vestige, UT Ants and DOOM Ants (replies 2026-12-07).
  Spec: docs/specs/FORMA-0001-texture-addon.md, gated by review-contract
  (loop log docs/reviews/FORMA-0001-texture-addon-loop-log.md).
  Shipped 2026-12-07: crates/forma-texture (CLI, MCP server, preview),
  merged into ants-integration and pushed at 72741d4; the spec §14
  questions are answered.
  **Layman:** Lets Forma models carry real textures: pictures, labels, see-through cut-outs and surface detail.
  Kind: implement.
  Source: user.

- ✅ [FORMA-0002] **Limit native load() and import() reads to the MCP --root folders.**
  PR #273 limits writes only; native forma-mcp still reads any .obj/.stl/.glb named in load(). Follow-up 1 in upstream issue #272. Fix with a test, then offer upstream.
  Shipped 2026-12-07: one --root becomes core's import root; several
  switch file loads off, as forma-texture does. Offered upstream 2026-12-07 as a comment on PR #273, which now
  conflicts with the Sculta rename.
  **Layman:** Stops an agent from pulling model files from anywhere on the computer into a scene.
  Kind: fix.
  Source: planned.

- ✅ [FORMA-0003] **Add a local gate script that pushes run first.**
  The pre-push hook reports no local gate (git config ants.gate.command unset). Add scripts/local-ci.sh running the ci.yml jobs we can run here (clippy -D warnings, workspace tests, wasm smoke, local path guard), set ants.gate.command, per local-gate.md.
  Share the machine (coding.md § 6, 2026-12-07): the gate script runs
  cargo with -j 4 and any pytest with -n 4, under quiet-machine.
  Shipped 2026-12-07: scripts/local-ci.sh runs all five ci.yml checks
  (clippy, tests, wasm smoke, path guard, OCCT STEP), and ci.yml calls
  it per job. Hook keys are committed in .ants/gate.conf; --docs runs
  the path guard.
  **Layman:** Makes every push run the same checks GitHub would, on this machine first.
  Kind: implement.
  Source: planned.

- ✅ [FORMA-0004] **Limit sculta-cad's file reads to a project folder.**
  sculta-cad has no --root option. In MCP mode its tools touch any
  file on the machine in three ways, all in crates/sculta-cad:
  - reads the "input" path: load_step_bytes_arg and load_script_text_arg
    (src/mcp.rs), and load_cad_path_or_inline (src/lib.rs, used by
    cad_cnc_check and cad_probe);
  - runs scripts whose load()/import() read any file: eval_sculta_scene
    (src/lib.rs) and eval_with_params (src/params.rs) build Scene::new();
  - writes the "out" path: cad_import_step and cad_params call
    export_scene_to_path.
  Add --root (repeatable, as sculta-mcp takes it) to --mcp; check
  "input" and "out" against the roots; give the scenes those roots as
  fs_import_roots. Keep the public lib API working for existing callers
  (src/main.rs, tests/cad_pipeline.rs). Test each of the three.
  Not installed or used by any project here (2026-12-08); the fix is
  for upstream and for a later install.
  Shipped 2026-12-08: sculta-cad --mcp takes --root (tests/mcp_roots.rs).
  The review also made both roots.rs copies refuse ".." after a
  missing folder. Reviewed by the games-88 and retrodb sessions.
  Since upstream #361 merged (2026-12-09), sculta-cad's --root is
  upstream's code; the fork's own is gone.
  **Layman:** Stops the CAD tool from pulling model files from anywhere on the computer into a scene.
  Kind: security.
  Source: user-2026-12-07.

- ✅ [FORMA-0005] **Merge upstream's Forma-to-Sculta rename into the fork.**
  Upstream wrong-nebula/forma is now wrong-nebula/sculta: every crate
  and binary is renamed (forma-mcp is now sculta-mcp), the npm package
  is now sculta-3d, and a large hardening commit (97141a4) came with it.
  Plan the merge as its own step, including forma-texture, the
  installed binaries in ~/.local/bin, the user-scope MCP servers other
  projects use, and the fork's upstream remote, which still points at
  wrong-nebula/forma.
  Shipped 2026-12-08: merged upstream at badf9ba (includes PR #273 with
  the FORMA-0002 limit). forma-texture is now sculta-texture; tx reset
  keeps the --root limit (new test). sculta, sculta-mcp and
  sculta-texture are installed in ~/.local/bin with user-scope MCP
  servers sculta and sculta-texture. Reviewed by the claude-config
  session. The old forma* binaries and MCP servers were removed
  2026-12-09, after every Forma-using project had switched.
  **Layman:** Brings the fork up to date with the original project's new name, Sculta, and updates the tools your other projects use.
  Kind: chore.
  Source: user-2026-12-07.

- ✅ [FORMA-0006] **Offer the tx reset --root fix upstream.**
  Upstream's merged PR #273 rebuilds the scene on tx reset without its
  fs_import_roots, so after a reset load() reads any file again. Fixed in
  the fork by the FORMA-0005 merge, with a test. Offer upstream as one
  small PR with that test, once the user says yes.
  Shipped 2026-12-08: offered as wrong-nebula/sculta#346, which upstream
  merged the same day.
  **Layman:** Sends the fix that keeps the project-folder limit after a scene reset to the original Sculta project.
  Kind: security.
  Source: review-2026-12-08.

- ✅ [FORMA-0007] **Use one path checker for every --root limit.**
  Three checkers test paths against --root, each with its own rules:
  sculta-mcp's canonical_path, the roots.rs module copied into
  sculta-texture and sculta-cad, and core's Scene::resolve_import_path.
  All three crates depend on sculta-core, so move one checker there
  and use it everywhere. Worth offering
  upstream with FORMA-0006.
  Also give sculta-texture --mcp and eval the exit-2 check sculta-cad
  has: refuse an empty --root= and a --root that is not an existing
  folder (games-88 review, 2026-12-08).
  Shipped 2026-12-08: sculta-core's roots module is the one checker;
  sculta-mcp, sculta-cad, sculta-texture and core's import check use it.
  sculta-texture refuses a bad --root with exit 2 (tests/errors.rs); with
  several roots its load() now reads inside them instead of being off.
  Since upstream #361 merged (2026-12-09), sculta-mcp and sculta-cad use
  upstream's sculta_core::fs_roots instead; see FORMA-0032.
  **Layman:** Makes the project-folder limit work the same way in every Sculta tool, so a fix in one place fixes them all.
  Kind: refactor.
  Source: review-2026-12-08.

- ✅ [FORMA-0008] **Give the npm sculta-mcp the same --root checks as the native one.**
  bin/sculta-mcp.mjs (npm "sculta-mcp" and "sculta-3d-mcp") has its own
  --root parser and resolver. It drops --root "", --root=, a bare --root
  and SCULTA_MCP_ROOT=":" silently, so it runs with no limit; it accepts
  a missing folder; and its canonicalPath collapses missing/../a/b to
  a/b. Match the native rules: exit 2 on a bad root, refuse ".." after a
  missing folder, and a root that cannot be resolved allows nothing.
  Upstream code; our installs use the native binary (retrodb review of
  FORMA-0007, 2026-12-08).
  Shipped 2026-12-08: bin/sculta-mcp.mjs exits 2 on a blank, bare or
  missing --root and on a SCULTA_MCP_ROOT naming no folder, refuses ".."
  after a missing folder (tests/npm_smoke.mjs step 7), and exits 2 on a
  root it cannot resolve (on Windows, "C:foo"; untested, CI is Linux
  only), where the native server starts and refuses every path.
  Review fixes 2026-12-08: bin/blend-bridge.mjs saved a .blend at
  path.resolve(out), which collapses ".." after a symlinked folder on
  paper, so it could save outside the root (upstream bug, retrodb); it
  now resolves the folder on disk. Windows drive-relative paths (D:foo)
  are refused. Reviewed by the retrodb and demoreel sessions.
  The ".." fix (realPath and the bridge) is offered upstream as
  wrong-nebula/sculta#347: on upstream main, root/link/../x.stl, with
  link pointing outside the root, was written outside it. Upstream
  merged #347 on 2026-12-08.
  The exit-2 half is offered upstream as wrong-nebula/sculta#359
  (branch fix/npm-root-exit-2, reviewed by retrodb), opened 2026-12-08.
  **Layman:** Makes the npm version of the Sculta server refuse a blank or missing project folder instead of silently running with no limit.
  Kind: security.
  Source: review-2026-12-08.

- ✅ [FORMA-0029] **Rebuild the checked-in wasm/sculta.wasm on ants-integration.**
  The committed wasm is older than the Rust source, so tests/npm_smoke.mjs
  fails at step 3 (the rand() error message differs). With a fresh
  `npm run build:wasm` all 7 steps pass. Rebuild and commit it, and
  check whether upstream main has the same gap.
  Done on the fork 2026-12-08. Upstream main's wasm (4b503f9) predates
  later source merges, so it likely has the gap too; not built to check.
  **Layman:** The web version of Sculta is out of date on our branch, so one of its tests fails until it is rebuilt.
  Kind: fix.
  Source: forma-0009-gate-2026-12-08.

- ✅ [FORMA-0033] **Merge upstream Sculta 0.4.7 into ants-integration.**
  Merged upstream main at bdf8553 (v0.4.7 + 0.4.8-dev) as e34a1d4; conflicts and resolutions are in its commit body. Gate green (clippy, test, wasm, paths, occt); reviewed by vestige and doom-ants. Installed binaries rebuilt 2026-12-15. Change for users: ASCII STL import now welds only identical positions. Upstream now takes issues only, no PRs (CONTRIBUTING.md, 2026-12-15). gitleaks flagged 36 test-replay tokens (tpbt1_) in upstream tear.pins.json; .gitleaks.toml now passes exactly that token shape (user, 2026-12-15).
  Pushed to origin/ants-integration at 2d28cad, 2026-12-15.
  **Layman:** Brings the author's latest release into our version, with our own fixes kept.
  Kind: implement.
  Source: user-2026-12-15.

## FP02 — Ideas from other forks

- ✅ [FORMA-0009] **Make the Blender bridge use private temp files and pass paths as arguments.**
  Upstream writes a guessable /tmp/sculta_blend_bridge_<pid>_<n>.glb
  and builds Python code with the paths inside (--python-expr), in
  bin/blend-bridge.mjs and crates/sculta-core/src/export.rs. Use a private
  temp folder, create files exclusively, and pass paths after "--" to a
  fixed script. Idea from upstream PR #270 (kinaut); its caps are
  FORMA-0026. Test, then offer upstream.
  Done on the fork (9371bba, 53aafe8). Offered upstream as a comment
  on #270, 2026-12-08 (user said yes); open a separate PR only if asked.
  Checked 2026-12-23: both commits are on ants-integration. Not covered: a run
  against a real Blender (not installed here).
  **Layman:** Stops another program on the computer from swapping the temporary file Sculta hands to Blender.
  Kind: security.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0010] **Port custom .ttf/.otf fonts for text3d from upstream PR #209.**
  The built-in text3d font is 5x7 pixels, A-Z and digits only. PR #209
  (morelandjo) adds font="file.ttf" via ttf-parser, with tests. Its
  load_asset_bytes checks only the old single import root: route font
  reads through the sculta-core roots checker, and say so on #209.
  Credit the author in the commit.
  Done on the fork: font reads use load()'s root check and size cap.
  Still to do: tell #209 about the root check (the user posts it).
  2026-12-26: closed. #209 can no longer take a comment: upstream has
  turned pull requests off.
  **Layman:** Lets models carry signs and labels in real typefaces instead of a blocky pixel font.
  Kind: feature.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0011] **Take the open upstream import fixes that matter for game assets.**
  Upstream merged #342 (quantized glTF positions) on 2026-12-08; the fork
  has it. Still open upstream: #315 glTF triangle strips (draft), #316 fine
  OBJ/STL geometry (draft), #291 GLB weld per node, #283 GLB weld
  grid, #49 ASCII STL facets, #51 small OBJ/3MF coordinates. Most use pre-rename paths, so
  port by hand or wait for each to merge.
  Shipped 2026-12-09, each with its PR's test: #291
  (tests/glb_node_weld.rs), #315 (issue_regressions.rs,
  glb_import_accepts_indexed_and_nonindexed_triangle_strips) and #49
  (tests/stl_facets.rs). #49 as written refused FACET in capitals, which
  sculta-print's tests feed it; the port reads keywords in any case. Not
  taken: #283, whose test already passes since #342 sized the weld grid
  from the model; #316, because exact welding would leave near-equal
  OBJ/STL seam vertices apart; #51, which rewrites every exported
  OBJ/3MF number for sub-micrometre gains games do not need.
  ut-ants review 2026-12-09: #291 measured on real GLBs with sculta
  inspect, before and after. Chest prop (lid on body): 1 shell, 10 open
  edges before; 2 shells, 18 open edges after. DM-Bishop: non-manifold
  edges 410 to 280, open edges 801 to 861. Kept: separating touching
  parts is the fix's aim, and neither model was closed before. #49 now
  refuses an ASCII STL with a quad facet or a vertex outside a facet,
  which used to load misaligned; intended.
  **Layman:** Lets Sculta read more downloaded 3D models correctly.
  Kind: fix.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0012] **Show metal, roughness and normal maps in the sculta-texture preview.**
  Port the shading of upstream PR #41 (GGX, studio light, ACES tone
  mapping, smooth normals) into crates/sculta-texture/src/render.rs, not
  core. Upstream is unlikely to take #41 into core (CONTRIBUTING rule 4).
  Moved up: texture work may be needed sooner (user, 2026-12-08).
  Shipped 2026-12-26.
  **Layman:** Makes texture previews look like the finished game asset.
  Kind: feature.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0013] **Add texture baking to sculta-texture: ambient occlusion, normal maps and lightmap UVs.**
  The swaindrops fork (formaPro) has a tested baker: AO, high-to-low
  normal maps, chart-edge padding, a second UV set for lightmaps, one
  atlas across parts. It rewrites core, so port the methods into our
  add-on under a new FORMA spec. Check upstream PR #265 (forma-gamedev,
  by the author, FORMA-0018) first: it bakes AO and lightmap UVs too.
  Moved up: texture work may be needed sooner (user, 2026-12-08).
  Shipped as the opt-in tool sculta-gamedev: detail levels, collision
  shapes, light-map UVs, baked and set pictures, --root.
  **Layman:** Lets Sculta paint shadows and surface detail into textures, as games expect.
  Kind: feature.
  Source: fork-survey-2026-12-08.

- 🚫 [FORMA-0014] **Watch upstream PRs worth having when they merge.**
  #265 forma-gamedev (author; add --root to its MCP server, which
  writes anywhere, and fit it with sculta-texture); #268 MCP schema under
  800 tokens; #335 procedural textures; #345 faster vertex weld;
  #200 and #240 boolean exactness; #216 merge() and parent hierarchy;
  #160 and #162 bigger, faster previews; #136 repeated --out refused;
  #270 scene part and face caps; #250 sculta-rig if a game needs rigs;
  #52 error reply for malformed MCP requests.
  Split into one item per PR: FORMA-0018 to FORMA-0028 (user,
  2026-12-08).
  **Layman:** Lists improvements other people have offered Sculta that we will pick up once its author accepts them.
  Kind: investigate.
  Source: fork-survey-2026-12-08.

- 📋 [FORMA-0015] **Re-implement strict self-intersection and metric inset from the jawaadalah fork.**
  The fork (based on v0.4.2) rejects self-intersecting shells in strict
  mode, makes inset(amt) a true distance, and refuses silent bad input
  to revolve and text3d (8 tests). Too old to merge; check upstream
  first, then rewrite and offer upstream.
  2026-12-16: unblocked; first check what upstream main already does in
  --strict (it now refuses self-intersecting shells), then port only the
  gaps. Offer upstream as an issue, since PRs are off.
  **Layman:** Makes Sculta refuse broken shapes instead of quietly exporting them.
  Kind: feature.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0016] **Keep lights and cameras when load_scene() reads a glTF file.**
  The cykaan fork (forma-tr) exports lights (KHR_lights_punctual) and
  cameras and restores them in load_scene. It is core code, so offer it
  upstream first. Also from that fork: a size-first release profile
  (CLI 3.7 MB to 2.3 MB), slower code, so optional only.
  2026-12-26: planned (user). light() and camera() are in since upstream
  #472 and export correctly. Left: load_scene() drops both; run
  2026-12-26.
  Shipped 2026-12-26.
  **Layman:** Lets a model file carry its own lights and camera angle.
  Kind: feature.
  Source: fork-survey-2026-12-08.
  Priority: 4 — Small; only matters when a scene is read back.

- ✅ [FORMA-0017] **Add a triangle budget check and flat card shapes for game assets.**
  Ideas from the goodsoftrecs fork: --max-tris fails an export over a
  triangle budget; card() and poly2d() make one-sided flat shapes for
  foliage and decals. Its code adds a T= field to every summary line
  (more tokens), so write our own. Vestige wants this for trees and
  plants (2026-12-08).
  2026-12-16: our own design, nothing upstream blocks it, and Vestige
  wants it.
  Done on the fork (4793e247): card(), poly2d(), eval --max-tris, tris().
  Not covered: decimate, subsurf, inset, remesh and bisect on flat shapes;
  the npm CLI has no --max-tris. Custom normals: FORMA-0053.
  **Layman:** Helps keep game models within the size a game can draw quickly.
  Kind: feature.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0018] **Port the game-asset tool of upstream PR #265, forma-gamedev.**
  The author's game-asset compiler: UVs, lightmap UVs, colliders, LODs,
  baked AO and PBR maps, Godot output. Its MCP server writes to any path:
  add --root, and make it work with sculta-texture. Its baking overlaps
  FORMA-0013. Vestige wants its LODs for trees and plants (2026-12-08).
  2026-12-26: planned (user). Upstream has turned pull requests off, so
  it will never merge there; the code was still downloadable and is kept
  as refs/scratch/pr-265 here (14,000 lines). Do it with FORMA-0013:
  both bake AO and lightmap UVs.
  Shipped with FORMA-0013 in sculta-gamedev; ported from wrong-nebula's
  work with faults fixed.
  **Layman:** Brings in the original author's game-asset tool, limited to the project folder.
  Kind: feature.
  Source: fork-survey-2026-12-08.
  Priority: 3 — Vestige wants its detail levels.

- ✅ [FORMA-0019] **Take upstream PR #268, MCP tool descriptions under 800 tokens, once it merges.**
  Shorter tool descriptions and leaner default output (tags move to
  inspect). The author asked for a rebase.
  2026-12-16: upstream turned off pull requests on 2026-12-15, so this
  cannot "merge"; the PR head is still fetchable (refs/pull/N/head).
  Port it ourselves: 266 added lines, base 486 commits behind main, so
  rewrite against main rather than cherry-pick.
  Done 2026-12-16 (option A, user's choice): every feature stays in the
  summary, so the 4 tools measure 1,074 o200k tokens (was 1,131), not
  under 800. Tags left default eval output for inspect(part=...); a
  first eval drops its repeated diff; print MCP replies are one-line
  JSON with the heatmap inline. Upstream's shorter 'did you mean' was
  not taken: the accepted-names tests want the full list.
  **Layman:** Makes every AI call to Sculta cheaper.
  Kind: optimize.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0020] **Port the procedural textures of upstream PR #335.**
  Opt-in sculta-tex: short material recipes baked to colour, ORM, normal
  and emissive maps, with labels and numbers. Then make our image sets
  work beside it.
  2026-12-26: planned (user). Upstream has turned pull requests off, so
  it will never merge there; the code was still downloadable and is kept
  as refs/scratch/pr-335 here (39,600 lines). Large to carry alone:
  choose which parts sculta-texture needs first.
  sculta-recipes: a short text recipe makes colour, surface and bump
  pictures and a texture set. Painting straight onto a model's shape is
  left out; it needs core changes and is a separate item.
  **Layman:** Lets Sculta make textures such as wood or metal from a short recipe instead of a picture.
  Kind: feature.
  Source: fork-survey-2026-12-08.
  Priority: 4 — Large, and pictures already work.

- ✅ [FORMA-0021] **Take upstream PR #345, faster vertex welding, once it merges.**
  Indexes dense vertex welds without changing results; has tests and a
  benchmark; merges cleanly.
  Done 2026-12-08: upstream merged it; the fork took it with upstream main.
  **Layman:** Makes big models load and export faster.
  Kind: perf.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0022] **Take upstream PRs #200 and #240, exact booleans, once they merge.**
  #200: exact results for touching solids instead of nudged retries.
  #240: weld tiny seam cracks instead of returning an open surface.
  2026-12-16: upstream turned off pull requests on 2026-12-15, so this
  cannot "merge"; the PR head is still fetchable (refs/pull/N/head).
  Port both: about 480 added lines in sculta-core. text3d now unions
  overlapping glyphs with boolean_op, so exact touching results help it
  too.
  Done 2026-12-16 with no port: upstream main fixed #190 its own way
  (split_touching_solids and the straddle check, with
  box_boolean_fuzz.rs), and the fork has it. #240's dense-union test and
  60 nearby variants give exact watertight results on the fork (no open
  edges, no approximate Boolean), so its weld fallback is not needed.
  **Layman:** Stops small cracks and errors where shapes are joined or cut.
  Kind: fix.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0023] **Let one mesh be the glTF parent of others, as in upstream PR #216.**
  Joins parts with several materials without a boolean, and lets one mesh
  parent others (LOD and collision nodes). See which the author picks.
  2026-12-26: planned (user). merge() is in since upstream 058d7f4.
  Left: group("body") makes an empty node beside the mesh body, not a
  mesh that holds its detail levels; run 2026-12-26. Upstream has turned
  pull requests off, so it will never merge there; the code was still
  downloadable and is kept as refs/scratch/pr-216 here.
  Shipped 2026-12-26.
  **Layman:** Lets a model keep several materials and its detail levels in one tidy file.
  Kind: feature.
  Source: fork-survey-2026-12-08.
  Priority: 4 — group() covers most uses.

- ✅ [FORMA-0024] **Take upstream PRs #160 and #162, bigger and faster previews, once they merge.**
  A configurable preview size limit with a warning, and multi-core
  rendering (8K renders about 3x faster). #162 is a draft.
  2026-12-16: upstream turned off pull requests on 2026-12-15, so this
  cannot "merge"; the PR head is still fetchable (refs/pull/N/head).
  Port #160 (157 lines) now; #162 is a draft at 605 lines, take it only
  if previews prove slow.
  Shipped 2026-12-17 (d4be5e2): #160 ported, with the pooled buffers
  freed after a render above 2048 px and SCULTA_MAX_RENDER_SIZE capped
  at 32768. #162 not taken: previews are not slow.
  **Layman:** Makes large preview pictures possible and quicker.
  Kind: perf.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0025] **Take upstream PR #136, refuse a repeated --out, once it merges.**
  A repeated --out, --render or --draw exits 2 instead of silently
  dropping the first path. Port sooner if an agent trips on it.
  2026-12-16: upstream turned off pull requests on 2026-12-15, so this
  cannot "merge"; the PR head is still fetchable (refs/pull/N/head).
  Port it ourselves: 49 lines in sculta-cli.
  Done 2026-12-16: eval's model --out already repeats on purpose (issue
  393), so only the picture paths refuse a second value, in both the
  native and the Node CLI.
  **Layman:** Stops a mistyped command from quietly losing a file.
  Kind: fix.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0026] **Take the scene part and face caps from upstream PR #270 when upstream decides.**
  Caps on parts and faces per scene stop a script from using all the
  memory. The Blender bridge part of #270 is FORMA-0009; the rest
  clashes with our --root work.
  2026-12-16: upstream turned off pull requests on 2026-12-15, so this
  cannot "merge"; the PR head is still fetchable (refs/pull/N/head).
  Port only the scene part and face caps from #270 now; upstream will
  not decide on a PR.
  Done on the fork (265454e6): 1,000,000 faces and 4,096 instances per
  scene, half that on the HTTP server. Shared copies count only where they
  are unpacked. Not covered: a cap on the number of tiny parts, and undo
  snapshots.
  **Layman:** Stops one runaway model script from freezing the computer.
  Kind: security.
  Source: fork-survey-2026-12-08.

- ✅ [FORMA-0027] **Port the character rigging of upstream PR #250, sculta-rig.**
  Opt-in crate for rigged, skinned glTF characters, poses and clips.
  The author has not answered the proposal (issue #249).
  2026-12-26: planned (user). Upstream has turned pull requests off, so
  it will never merge there; the code was still downloadable and is kept
  as refs/scratch/pr-250 here (32,800 lines). A crate of its own; no
  game has asked for it yet.
  sculta-rig: lists clips, draws a .glb at any moment, compares two
  files and counts mesh faults. The parts that build one particular
  character are left out. Giving a Sculta model bones is a separate
  item.
  **Layman:** Would let Sculta make characters that can move in a game.
  Kind: feature.
  Source: fork-survey-2026-12-08.
  Priority: 5 — No game needs it yet.

- ✅ [FORMA-0028] **Answer malformed MCP requests with an error, as in upstream PR #52.**
  The npm server drops null, [] and {} requests with no reply and
  answers a wrong-version request as valid; this answers each with
  error -32600 and keeps the session. Low value.
  2026-12-26: planned (user). Upstream has turned pull requests off, so
  it will never merge there; the code was still downloadable and is kept
  as refs/scratch/pr-52 here (42 lines). null, [] and {} still get no
  reply, from the npm server and the native one; run 2026-12-26.
  Shipped 2026-12-26.
  **Layman:** Makes the server say what went wrong instead of staying silent.
  Kind: fix.
  Source: fork-survey-2026-12-08.
  Priority: 4 — Small and low value.

- ✅ [FORMA-0030] **Fix two text3d font gaps found on real system fonts.**
  Script fonts whose letters touch (Z003-MediumItalic.otf) fail the
  overlap check; union the glyphs or space them. Variable CJK fonts
  (NotoSansCJKjp-VF.otf, CFF2) gave "no visible glyphs": fixed 2026-12-15 by building ttf-parser with variable-fonts (tests/font_text3d.rs). From the
  retrodb review: kerning reads only the legacy kern table, not GPOS,
  so modern fonts space loosely; and holes are found by nesting depth
  only, so a same-winding contour inside another may be cut as a hole
  (unverified). All come from PR #209 itself; upstream has no font loading (PR #209 closed; PRs now disabled). Upstream issue #386 asks for it and lists the same gaps plus self-crossing contours and zero-width spikes.
  2026-12-16: overlapping glyphs and strokes now joined, holes told
  apart by winding (same-winding contour stays solid). GPOS pair kerning now read per script as HarfBuzz does; it matches HarfBuzz on 2,951 pairs over 479 system fonts. Self-crossing outlines (の, and '&' in Adwaita Sans and Cantarell) are redrawn by non-zero winding before extruding (nonzero.rs); zero-width spikes and the same-winding contour on the outline's edges are locked by tests. Checked over 24,446 glyphs against a non-zero area reference. ttf-parser 0.25.1 recurses without end on an extension lookup naming itself (fixed upstream in harfbuzz/ttf-parser#235, not yet released); text3d vets lookups first.
  **Layman:** Makes joined-up handwriting fonts and Chinese or Japanese fonts work for 3D text.
  Kind: fix.
  Source: forma-0010-font-check-2026-12-08.

- ✅ [FORMA-0031] **Bound ear_clip_2d work so a degenerate polygon cannot stall a call.**
  crates/sculta-core/src/curves.rs ear_clip_2d allows n^2 passes of
  O(n) each. A crafted 2,048-point font glyph (about 8e9 steps), or a
  large user extrude2d outline, can pin a core. Give it a guard linear
  in n, or cap outline points for extrude2d as text3d now does.
  Shipped 2026-12-16, pushed at e5db028 (5f08a81, e8c790a), reviewed by
  the hearth session: the ear search resumes after the last cut and
  returns empty past an 8n^2 budget; a thin C costs 0.5 n^2. The no-ear
  fallback it found is FORMA-0036.
  **Layman:** Stops a deliberately awkward shape from freezing Sculta.
  Kind: security.
  Source: bonedry-review-2026-12-08.

- 📋 [FORMA-0032] **Use upstream's fs_roots checker in sculta-texture and drop the fork's roots module.**
  Upstream #361 added sculta_core::fs_roots, now used by sculta-mcp, sculta-print and sculta-cad. The fork's sculta_core::roots still serves sculta-texture and Scene's load() check. It refuses a ".." after a missing folder, where fs_roots collapses it on paper; decide whether that rule is worth offering upstream before moving to fs_roots.
  2026-12-09, retrodb review: fs_roots let a write escape a root through
  a symlink whose target holds "..", and through ".." after a missing
  folder; a non-UTF-8 SCULTA_MCP_ROOT meant no limit. Fixed on the fork:
  fs_roots now uses the fork's resolver (tests/fs_roots_escape.rs) and
  refuses a non-UTF-8 value (sculta-mcp tests/root_args.rs). Reported to upstream privately on 2026-12-09. Still to do: retire roots.rs once upstream ships a fix.
  **Layman:** Leaves one folder-limit check in Sculta instead of two.
  Kind: refactor.
  Source: upstream merge, 2026-12-09.

- ✅ [FORMA-0034] **Bound ear_clip_simple in sculta-cad STEP import the way ear_clip_2d now is.**
  crates/sculta-cad/src/step_import.rs ear_clip_simple has the same
  restart-from-the-first-corner ear search, O(n^3) on a crafted face.
  Resume after the last cut and refuse past an n^2 budget, as
  curves.rs ear_clip_2d does since FORMA-0031.
  Shipped 2026-12-16, pushed at 63d2cc9 (21d88ef, 63d2cc9):
  ear_clip_simple is gone; STEP planar faces keep their linear
  nearest-corner hole bridging and clip with sculta-core ear_clip_2d
  (pub). A 4000-point crafted face went from 9.7 s to under 1 s. Review
  (review-code --single) found that routing through core
  triangulate_polygon_with_holes_2d made an 800-hole face take 4.6 s, so
  63d2cc9 kept STEP bridging.
  **Layman:** Stops a deliberately awkward CAD file from freezing Sculta on import.
  Kind: security.
  Source: hearth-review-2026-12-16.

- ✅ [FORMA-0035] **Check in a small CFF2 test font so the variable-font test runs everywhere.**
  tests/font_text3d.rs reads openSUSE's NotoSansCJKjp-VF.otf and skips
  where it is missing (GitHub's Ubuntu runners). Subset the two test
  glyphs into an OFL fixture with its licence. Running the subsetter
  was blocked in the 2026-12-16 session.
  Shipped 2026-12-23 (22340b43): the test reads a 3.7 KB two-character cut
  of the font, stored with its licence and the command that made it.
  **Layman:** Makes one font test run on every computer, not only this one.
  Kind: test.
  Source: hearth-review-2026-12-16.

- ✅ [FORMA-0036] **Stop ear_clip_2d's no-ear fallback from emitting triangles outside the outline.**
  When no corner passes the ear test (collinear runs, walls thinner
  than the 1e-11 tolerance, e.g. a C with wall 1e-6), curves.rs cuts
  the largest corner with no point-inside check. The hearth review saw
  it fire in 292 font/character runs, 119 not watertight (the © in
  clacon.ttf and gallant12x22.ttf). Pre-dates FORMA-0031. Fix as
  earcut does (cure local crossings, then split), or fail.
  2026-12-16, hearth re-review of 6343746: over 479 fonts, leaking
  glyphs fell from 81 to 27, but SyrCOM 'x' (all 18 SyrCOM fonts) went
  from watertight to leaking: its third contour now takes this fallback
  34 times, and the unions with it are dropped as leaky. About 66 SyrCOM
  rows (x, y, ý, ÿ) now give overlapping shells where bc26c3b gave one
  wrong shell.
  Shipped 2026-12-16, pushed at cf2199d (feefcdd, 7422b41, cf2199d),
  reviewed by the retrodb and ants-terminal sessions: no unchecked cut;
  outlines that touch or cross themselves are cut into pieces first.
  70 characters over 479 installed fonts: 23 leaking glyphs before,
  all 24421 watertight after. Open (retrodb, low): a hole edge running
  along the outline into a point it passes twice may splice at the
  wrong copy; not reached by the sweep.
  **Layman:** Stops some letters and very thin shapes from coming out with holes or extra bits.
  Kind: fix.
  Source: hearth-review-2026-12-16.

- ✅ [FORMA-0037] **Bound extrude2d's self-crossing retry so a heavily crossed outline cannot stall text3d.**
  When text3d's untangling gives up on a glyph (past its cut cap or
  budget), extrude2d's crossing retry (insert_crossings, then ear
  clipping, curves.rs) runs on the raw outline: one {101/50} star
  takes about 7 s, and 64 such glyphs fit MAX_TEXT_POINTS. Share a
  budget across one text3d call, or refuse such glyphs outright.
  Found by tests/font_text3d.rs
  text3d_falls_back_on_a_glyph_too_tangled_to_untangle (now {61/30},
  about 1 s).
  Shipped 2026-12-16, pushed at 52a7b3b (1c2ccc7, a1e0b7d, 52a7b3b),
  reviewed by the hearth session: insert_crossings refuses once the cut
  outline would pass 4096 points; the retry is charged its counted steps
  against a budget text3d shares across a text, and one that cannot cut
  is skipped. {101/50} 50 s to 2 ms (debug); the worst left is one retry
  per text, about 0.7 s release. 479-font sweep unchanged. Not counted:
  hole bridging, and the uncharged first pass.
  **Layman:** Stops a deliberately tangled letter shape from making Sculta hang for minutes.
  Kind: security.
  Source: forma-0030-review-2026-12-16.

- ✅ [FORMA-0038] **Bound the hole bridging in sculta-core triangulate_polygon_with_holes_2d.**
  choose_hole_bridge scans every stitched corner against every edge per hole,
  outside the ear-clip budget: about H*N^2. Measured 2026-12-16 through a
  STEP test face: 800 four-point holes took 4.6 s, 200 took 0.1 s. It
  serves extrude2d, text3d, ops, deform and remesh. Use earcut's ray-cast
  bridge (linear per hole) and rerun the 479-font sweep.
  Shipped 2026-12-17 (99e9042): earcut's ray-cast bridge, checked with
  the #184 tests; the old full search runs only when that check fails,
  on one budget per operation, and a hole with no checked bridge fails
  the triangulation. Measured in --profile ci: 800 holes 5.0 s to 0.05
  s; 479-font sweep and glyph areas unchanged.
  **Layman:** Stops a shape with hundreds of holes from freezing Sculta.
  Kind: security.
  Source: review-code-2026-12-16.

- ✅ [FORMA-0039] **Cap the points per planar face in sculta-cad STEP import.**
  ear_clip_2d's budget is 8n^2; collect_face_loops caps nothing, so a face
  of 2.5e5 points could run about 3e10 steps (review estimate, not
  measured). Skip a face past a cap and count it in skipped_faces, as
  text3d caps glyph points.
  Shipped 2026-12-16 (0d523c1): a planar face over 16,384 points across
  its loops gets no triangles and is counted in skipped_faces. Measured
  in release: a crafted face takes 0.6 s at 16,000 points and 28 s at
  32,000.
  **Layman:** Stops one enormous flat face in a CAD file from stalling the import for minutes.
  Kind: security.
  Source: review-code-2026-12-16.

- ✅ [FORMA-0040] **Pick the largest loop as outer when a STEP face has no FACE_OUTER_BOUND.**
  tessellate_planar_face takes loop 0 as outer when no bound is flagged
  outer (ISO 10303-42 allows this), so a hole listed first becomes the
  outer loop. Choose the loop with the largest projected area. Found by
  the FORMA-0034 review; pre-dates it.
  Shipped 2026-12-16 (0d523c1): with no bound flagged outer, the loop of
  largest finite projected area is the outline; a NaN loop never wins,
  ties keep the first.
  **Layman:** Imports some valid CAD faces correctly instead of as wrong or missing triangles.
  Kind: fix.
  Source: review-code-2026-12-16.

- ✅ [FORMA-0041] **Check STEP knot multiplicities and degree before building a NURBS knot vector (upstream #682).**
  A crafted B_SPLINE_SURFACE_WITH_KNOTS asked sculta-cad for 8 GB and
  aborted it. Shipped 2026-12-17 (0a954b6): the degree must fit the
  control net and be at most 25, and the multiplicities must sum to
  control points + degree + 1, before anything is allocated.
  **Layman:** Stops a booby-trapped CAD file from making the import use gigabytes of memory and crash.
  Kind: security.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0042] **Warn when a mesh list is bound to a plain name (upstream #774, #777).**
  Shipped 2026-12-17 (c613886): the warning also says when an earlier
  part of that name is still exported.
  **Layman:** Tells you when a list of shapes you named will not appear in the model.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0043] **Warn when mat() or color() clamps a value (upstream #776).**
  Shipped 2026-12-17 (96037df): colour, alpha, metallic, roughness,
  emissive, transmission, ior and emissive_strength.
  **Layman:** Tells you when a colour like (255,128,0) was cut down, instead of silently turning orange into yellow.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0044] **Warn when text3d's built-in font turns lowercase into capitals (upstream #765).**
  Shipped 2026-12-17 (5145281).
  **Layman:** Tells you when lowercase letters in 3D text came out as capitals.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0045] **Warn when smooth() or decimate() clamps a value (upstream #761).**
  Shipped 2026-12-17 (c5f260b).
  **Layman:** Tells you when a smoothing angle or face count you asked for was changed.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0046] **Check extrude2d() holes before triangulating: outside, touching or overlapping (upstream #775).**
  Shipped 2026-12-17 (daf3b60): extrude2d() names the hole at fault.
  Holes may still meet the outline or each other at corners of both,
  as the FORMA-0036 font shapes need; only extrude2d() runs the check.
  **Layman:** Gives a clear message when a hole in a flat shape is in the wrong place.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0047] **Let shell() on a small-module gear handle the band of thicknesses it refuses (upstream #767).**
  Shipped 2026-12-18 (279fedb): the bow-tie offset is split and the
  largest loop kept; a dropped loop half its size or more still fails.
  **Layman:** Lets thin gear shells work at every thickness, not just some.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0048] **Warn when vcolor() clamps a colour above 1, as mat() now does.**
  Shipped 2026-12-17 (353b1f5): color, low, high and shadow; colours
  vcolor() ignores stay silent.
  **Layman:** Tells you when a vertex colour like (255,128,0) was cut down.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0049] **Import STEP faces whose surface or trim curve is a COMPLEX instance (upstream #768).**
  Shipped 2026-12-22 (a985ee1e): ported from upstream 4fc3de6c and 70816cdc,
  which also trims b-spline faces (#769). The fork adds bounds on crafted
  files, keeps the cavity of hollow parts and gives repeatable meshes.
  **Layman:** Imports more CAD files from programs like HiCAD without missing faces.
  Kind: fix.
  Source: upstream-issues-2026-12-17.

- ✅ [FORMA-0050] **Merge upstream main of 2026-12-22 into ants-integration.**
  Shipped 2026-12-22 (0f5873f0): merged up to 9a2e4cae. The fork's own STEP
  import, gear shell(), hole check and text3d stay; the rest is upstream's.
  review-code found 12 problems: 11 fixed in the merge, one is FORMA-0051.
  Two STEP import bugs went upstream as #866 and #867.
  **Layman:** Brings in the original project's newest features and fixes while keeping our own.
  Kind: chore.
  Source: upstream-check-2026-12-22.

- ✅ [FORMA-0051] **Make repair()'s hole filling follow ear_clip_2d's rules.**
  Upstream's new ear_clip_hole_3d (core repair.rs), merged by FORMA-0050,
  cuts a corner unchecked when no valid ear is left
  (`tris.push([prev, curr, next]);`), so a patch can leave the opening's
  outline, and it has no step budget. ear_clip_2d lost both faults in
  FORMA-0036 and FORMA-0038. Found by reading, not yet reproduced: write
  the failing test first. Not fixed in the merge: it is upstream's own
  new code, not a merge fault.
  Shipped 2026-12-23 (82b27b1a): a patch that would leave the opening or
  reuse a full edge is refused and the hole stays open. Clipping is
  O(n^2): 4096 points took 85 s, now under 1 s. Openings that meet at a
  corner are filled one by one. An island inside an opening: FORMA-0052.
  **Layman:** Stops the mesh repair tool from filling a gap with a patch that sticks out.
  Kind: fix.
  Source: review-code-2026-12-22.

- ✅ [FORMA-0052] **Stop repair() capping both the opening and an island inside it.**
  repair_mesh traces each boundary loop on its own, so a ring-shaped
  opening gets one patch over its outer rim and another over the
  island. Upstream code; found by reading in the FORMA-0051 review, not
  yet reproduced: write the failing test first.
  Done on the fork (03c4102b): a flat opening is filled around its islands.
  Not covered: islands on a curved opening, off its plane or facing the
  other way, and rare gaps where loops share several corners.
  **Layman:** Stops the repair tool covering a loose piece that sits in the middle of a gap.
  Kind: review-fix.
  Source: review-code-2026-12-23.

- ✅ [FORMA-0053] **Let a script set the normals of flat foliage shapes.**
  Vestige asked for this on 2026-12-23, after FORMA-0017 added card() and
  poly2d(). Two modes: every normal straight up (grass), and normals
  pointing outward from a centre (bushes, tree crowns). The .glb export must
  write the chosen normals, and later ops must keep or clearly drop them.
  Done 2026-12-23: normals("up") and normals("out", at=). Flat shapes only.
  Moves and copies keep them; ops that rebuild faces drop them with a note.
  TANGENT.w now comes from the UVs, so normal maps stay consistent.
  **Layman:** Lets a game light leaf cards like a soft round bush instead of as flat boards.
  Kind: feature.
  Source: vestige-2026-12-23.

- ✅ [FORMA-0054] **Merge upstream main up to d7529fc8 into ants-integration.**
  d7529fc8 is the newest upstream commit whose CI passed (checked
  2026-12-23). Later commits fail their own CI: a sculta-cad MCP test and
  the binary size limit. Merge those once upstream is green again.
  They overlap FORMA-0010 (TTF text3d), FORMA-0012 and FORMA-0013
  (textures, box_uv), so check them before starting those.
  Shipped 2026-12-23. STEP hole bridging stays on core's bounded search.
  The review also fixed upstream's cylinder tag on flat-sided outlines
  (reported as upstream #917). Its other findings are FORMA-0055 to 0062.
  **Layman:** Brings in the original project's newest tested fixes, including the two STEP import bugs we reported.
  Kind: chore.
  Source: upstream-check-2026-12-23.

- ✅ [FORMA-0055] **Make the print gate judge holes correctly.**
  Upstream code (crates/sculta-print/src/gate.rs), read, not yet run:
  - blind depth is measured to the end of the whole part, not the hole's mouth;
  - a through hole counts as blind when other geometry lies beyond it;
  - holes are matched by position alone, ignoring size and "required";
  - a half-round notch passes as a bore; an oval hole passes as round;
  - a hole tilted up to about 8 degrees matches, unchecked;
  - unknown spec keys are ignored, so a typo skips a check;
  - only the 32 largest cylinders are seen (core features.rs).
  **Layman:** Stops the print check from approving a part whose holes are the wrong depth, shape or place.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 2 — It can pass a wrong part or fail a right one.

- ✅ [FORMA-0056] **Keep colours and UVs when a shallow cut refines a cylinder.**
  refine_analytic_cylinders_for_tool (core boolean.rs) rebuilds the faces
  and copies only tags, material and surface. Smoothing spans are copied
  unchanged while faces multiply. Upstream code; read, not yet run:
  cyl(1,2) | vcolor(color=(1,0,0)) | cut(box(2,2,3, at=(1.997,0,0))).
  Reproduced 2026-12-23 on upstream 88c2e18c: the .glb has no COLOR_0.
  **Layman:** Stops a small cut in a round part from wiping its colours and texture layout.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 2 — It silently loses texture data on ordinary models.

- ✅ [FORMA-0057] **Let grid_on() cut more than 32 cells.**
  grid_on extrudes its lattice through extrude_region_2d, which refuses
  more than 32 holes. Read, not yet run: box(10,10,1) | grid_on(top,
  du=1, dv=1). Upstream code.
  Reproduced 2026-12-23 on upstream 88c2e18c: "extrude2d exceeds maximum
  of 32 holes".
  **Layman:** Makes the new grid-pattern tool work on ordinary panel sizes.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 3 — It refuses with an error; nothing wrong is produced.

- ✅ [FORMA-0058] **Make chord_tol() apply everywhere and undo cleanly.**
  Upstream code, read, not yet run:
  - undo, rollback and a failed eval keep chord_tol and its cap flag;
  - gear bores and the compact dialect ignore it, yet strict judges them;
  - clamping segs under chord_tol gives no warning, or a false one for
    sphere rings and torus.
  **Layman:** Makes the new smoothness setting behave the same for every round shape, and forget itself after an undo.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 3 — Strict sessions can stay marked as failed after an undo.

- ✅ [FORMA-0059] **Place parts correctly in the print tools.**
  Upstream code in crates/sculta-print, read, not yet run:
  - fixed placement passes a part floating above the bed (dfm.rs);
  - auto placement moves only 3MF files; other formats are saved unmoved
    while the report says otherwise (main.rs, mcp.rs);
  - plate_1.json gives per-object boxes without the shift;
  - a badly placed part is told its size is too big;
  - MCP takes any nozzle size, and a mistyped orientation means vertical.
  **Layman:** Stops the print tools from passing a part that floats above the bed, or saving one that was never moved.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 3 — The report can disagree with the saved file.

- ✅ [FORMA-0060] **Cut a window out of an extruded STEP wall.**
  tessellate_linear_extrusion_face (sculta-cad) takes any two loops for
  the two rims of a closed wall, so a window is joined to the outline.
  Also: a void shell the file names but lacks is dropped without a note.
  Upstream code, read, not yet run.
  **Layman:** Keeps the opening when a STEP file has a window in a curved wall.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 3 — Imports the wrong shape without saying so.

- ✅ [FORMA-0061] **Measure analytic clearance exactly on loose fits, and faster.**
  clearance(analytic=true) (core spatial.rs) falls back to a facet
  gap when the shaft is under about half the bore radius, still labelled
  analytic, and compares every triangle pair instead of using SpatialBvh.
  Upstream code, read, not yet run.
  **Layman:** Gives the true gap between a loose shaft and its hole.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 4 — About half a percent off by calculation, on loose fits only.

- ✅ [FORMA-0062] **Say when bevel() or deform("curve") changes what was asked.**
  bevel(shape=) falls back to the circular bevel on an open mesh with no
  warning (core ops.rs); deform("curve", subdivs=) stops at 16 silently.
  Docs: sculta spec limits gives bevel segs 1..8, and docs/reference/cli.md
  omits --chord-tol. Upstream code, read, not yet run.
  **Layman:** Warns when a rounding or bending setting was quietly ignored.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 4 — Only a missing warning; the shape is still valid.

- ✅ [FORMA-0063] **Keep exact round surfaces when a multi-part metre model is exported to STEP.**
  Scene::map_world_vertices (core scene.rs) moves the vertices but not the
  analytic surfaces; sculta-print scales whole scenes through it.
  Reproduced 2026-12-23: two cylinders r=0.01 m export with no
  CYLINDRICAL_SURFACE; the same model in mm exports two.
  Also reproduced 2026-12-23: sculta-print export --orient and
  convert --to-up y drop the exact surfaces, even for one part in mm.
  **Layman:** Keeps round parts truly round in STEP files made from models drawn in metres.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 3 — Exact round surfaces become flat facets without a warning.

- ✅ [FORMA-0064] **Keep each part's smoothing when a mixed-smoothing part is cut.**
  set_output_metadata (core boolean.rs) copies smoothing spans unchanged
  after a boolean, though they are face ranges and the faces have
  changed. Older upstream code; read, not yet run.
  About ten places in boolean.rs reorder or merge faces, so mapping the
  ranges at each is a wide change. Cheaper route to try first: mark each
  face of A with a temporary tag per range, then rebuild the ranges from
  the tags on the result and remove them.
  2026-12-26: shipped in 94351f94.
  **Layman:** Stops smooth and flat areas swapping places after a cut.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 4 — Shading only, on parts that mix smoothing settings.

- ✅ [FORMA-0065] **Let chord_tol() reach tubes, ellipses and slots.**
  FORMA-0058 covers cylinders, cones, spheres, tori, revolves, pipes, gear
  bores, circles and rounded rectangles. tube, arc_tube, ellipse2d and
  slot2d still use only their own segs, and strict mode does not say so.
  **Layman:** Extends the smoothness setting to the last few round shapes.
  Kind: enhancement.
  Source: review-code-2026-12-23.
  Priority: 4 — The listed shapes keep their fixed sides; nothing breaks.

- ✅ [FORMA-0066] **Find a hole with a finely divided round end in an STL file.**
  detect_cylinders (core features.rs) joins the first rings of a round
  end to the hole's wall, then rejects the whole group. Reproduced
  2026-12-23: a hole r=2 mm, 4 mm deep, ending in sphere(2, segs=64,
  rings=32), saved as STL, gives 0 detected bores; rings=16 gives 1.
  2026-12-26: shipped in 7f66ca6b.
  **Layman:** Lets the print check see round-bottomed holes in detailed STL files.
  Kind: fix.
  Source: review-code-2026-12-23.
  Priority: 4 — It fails a good part rather than passing a bad one.

- ✅ [FORMA-0067] **Keep large side pictures of a .gltf and read escaped file names.**
  The image limit (core import.rs) was the size of the geometry or the JSON,
  so a 24 KB picture beside a 1 KB model was dropped. File names were used
  without undoing %20 escapes. Both reproduced 2026-12-23.
  **Layman:** Loads textured glTF models that come with separate picture files.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — An ordinary textured glTF loses its picture or fails to load.

- ✅ [FORMA-0068] **Make load() honour the unit of USD, DAE, AMF and FBX files.**
  Only GLB, glTF and 3MF were scaled (core scene.rs). Reproduced 2026-12-23:
  a 10 mm USDA cube loads as 10 m in a metre scene; a 1 m FBX as 100 m.
  **Layman:** Loads models from more programs at their true size.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — Models load 100 or 1000 times the wrong size.

- ✅ [FORMA-0069] **Shrink the holes when offset2d() grows a shape.**
  Every outline was offset outwards, holes too (lang pipeline.rs). Reproduced
  2026-12-23: ring r10/r4, offset2d(1), height 1 gives volume 300, not 351.
  **Layman:** Gives the right shape when an outline with holes is made larger or smaller.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — The shape comes out wrong without a warning.

- ✅ [FORMA-0070] **Keep exact surfaces on moved copies, and small fit differences in GLB.**
  Trs::transform_mesh (core instancing.rs) moved the corners but not the exact
  surfaces, so inst() copies became flat facets in STEP. GLB export merged
  parts that differ by up to 0.01% of their size: bores of 5 and 5.02 mm came
  out the same. Both reproduced 2026-12-23.
  **Layman:** Keeps copied parts truly round in STEP files, and keeps small fit gaps.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — STEP files lose their exact round surfaces.

- ✅ [FORMA-0071] **Read and write VOX files at high resolution.**
  More than 100,000 voxels were refused, though a 64-step cube has 262,144. At
  128 steps the writer left an empty diagonal slit. Reproduced 2026-12-23.
  **Layman:** Makes detailed voxel models save without gaps and open again.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Sculta cannot reopen its own files.

- ✅ [FORMA-0072] **Ignore SVG shapes that are never drawn.**
  Shapes in clipPath, mask, pattern, marker and unused defs were extruded
  (core cad2d.rs): a clip rectangle became a plate with the artwork cut out.
  Reproduced 2026-12-23. use elements are still not followed.
  **Layman:** Extrudes only the visible part of an SVG drawing.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Common in SVG files from design tools.

- ✅ [FORMA-0073] **Label a Y-up OBJ as Y-up.**
  convert --to-up y wrote turned coordinates under the header up: Z (core
  convert.rs). Reproduced 2026-12-23.
  **Layman:** Makes converted OBJ files open the right way up.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — The file reloads lying on its side.

- ✅ [FORMA-0074] **Make connected(tol=) count parts within the tolerance.**
  Reproduced 2026-12-23: boxes 0.05 apart fail connected(tol=0.1), and the
  documented default of 1e-4 was not used. The one-part form still ignores tol.
  **Layman:** Lets a script check that parts nearly touch.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — A documented setting did nothing.

- ✅ [FORMA-0075] **Turn an arc_tube() in place.**
  rot= turned it about the world origin, after center= was applied. Reproduced
  2026-12-23.
  **Layman:** Puts a rotated arc tube where the script says.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — The part lands in the wrong place.

- ✅ [FORMA-0076] **Place the parts of a STEP assembly.**
  step_import.rs reads no transforms or mapped items: parts land at their own
  origin and repeated parts appear once, with no report. Confirmed by reading.
  **Layman:** Imports CAD assemblies with every part in its place.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — Every multi-part CAD assembly is affected.

- ✅ [FORMA-0077] **Read STEP length and angle units from the file's unit context.**
  The length unit is the one with the lowest entity number, so an inch file can
  import as mm. Cone angles are always taken as radians. Confirmed by reading.
  **Layman:** Imports STEP files in inches or degrees at the right size and shape.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — A part comes in at the wrong size or shape.

- ✅ [FORMA-0078] **Report what a STEP import leaves out.**
  sculta-cad convert drops the list of skipped faces and open parts; surface
  models and faceted solids beside a good solid are not counted; hyperbola and
  other unsupported edges become straight lines; the spline-only fallback counts
  nothing. Confirmed by reading.
  **Layman:** Warns when part of a CAD file could not be imported.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — An incomplete model is reported as complete.

- ✅ [FORMA-0079] **Build STEP torus faces from their own edges.**
  step_import.rs makes its own grid for a torus face, coarser than its
  neighbours' edges, ignores holes, and always takes the shorter arc. Confirmed
  by reading.
  **Layman:** Imports rounded edges and pipe bends without cracks.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Filleted parts import cracked.

- ✅ [FORMA-0080] **Keep uncoloured STEP faces uncoloured.**
  A face with no colour gets material 0, which is the first coloured face's.
  Overriding styles and named colours are ignored, and a style shared by two
  faces colours only one. Confirmed by reading.
  **Layman:** Stops one red face turning a whole imported part red.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Colours only.

- ✅ [FORMA-0081] **Read USD metadata, orientations and materials.**
  Reproduced 2026-12-23: customData on a mesh hides it; an orient op is
  skipped without a warning; UsdPreviewSurface materials are not read, though
  the format table lists them.
  **Layman:** Opens more USD models correctly, with their materials.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Some USD files fail to load or load turned.

- ✅ [FORMA-0082] **Keep every body when a rim is bevelled.**
  The exact rim bevel (core ops.rs) rebuilt the part from the outline it
  walked and dropped the rest. Reproduced 2026-12-24: box(1,1,2) with a second
  box added, then bevel(top_rim, 0.1), loses the second box.
  **Layman:** Stops a bevel from deleting other pieces of the same part.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 1 — Geometry disappears and the result still reads OK.

- ✅ [FORMA-0083] **Bevel leaning walls and hole corners.**
  Reproduced 2026-12-24: bevel(top_rim) leaves cone(2,1,3) unchanged, and
  bevel(vertical) skips the corners of an extrude2d hole.
  **Layman:** Applies a bevel to tapered shapes and to square holes.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — The bevel is missing and nothing says so.

- ✅ [FORMA-0084] **Keep a sealed cavity when repair() runs.**
  Repair turned every inward-facing shell outwards (core repair.rs).
  Reproduced 2026-12-24: a hollow 4 mm box goes from volume 56 to 72.
  **Layman:** Keeps hollow parts hollow when they are repaired.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — A hollow part becomes solid.

- ✅ [FORMA-0085] **Keep textures and exact surfaces when repair() runs.**
  repair_mesh (core repair.rs) rebuilds faces with only their tags and
  material, so UVs, vertex colours, set normals and exact surfaces are lost
  without a report. Confirmed by reading.
  **Layman:** Keeps colours and textures on repaired models.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — A textured model comes out plain.

- ✅ [FORMA-0086] **Make shallow cuts on a turned cylinder when given together.**
  A batch of cutters was tested against the facets, not the true cylinder (core
  boolean.rs). Reproduced 2026-12-24: two flats given with at=[...] leave the
  shaft unchanged, while each alone cuts it. Within one merged batch a shallow
  cutter beside a deep one may still be missed.
  **Layman:** Cuts shallow flats on a shaft even when several are made at once.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — A cut is skipped without a word.

- ✅ [FORMA-0087] **Do not certify an unproven part after a small cut.**
  After an in-place cut the old part is empty, and an empty part counted as
  proven (core boolean.rs, certify_from_operand). Confirmed by reading.
  **Layman:** Makes the strict check reliable after small cuts.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — Strict mode can pass a part that folds through itself.

- ✅ [FORMA-0088] **Mark only a cut's own walls as its seam.**
  A localized cut gave its number to every untouched face too (core
  boolean.rs), unlike a full one. Confirmed by reading.
  **Layman:** Lets a bevel follow the edge of a cut and nothing else.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — bevel(seam) can round edges that are not a cut.

- ✅ [FORMA-0089] **Colour the walls of a cut the same way every time.**
  With an unpainted cutter, a hole in a red part has red walls when it is round
  and grey ones when both shapes are boxes. Recommended rule: a cut shows the
  part's own colour, an added part keeps its own. Read, not yet run.
  Waiting-on: user (should the walls of a cut show the part's own
  colour, 2026-12-24). Recommended: yes, and an added part keeps its own
  colour.
  User decision 2026-12-24: cut walls take the part's own colour. No
  longer waiting on the user.
  2026-12-26: done for every cut, intersection and join, smooth ones
  too. A painted cutter still paints the walls.
  **Layman:** Makes holes in coloured parts look the same whatever their shape.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 4 — Colour only.

- ✅ [FORMA-0090] **Find contact on the flats and keys of a round shaft.**
  The analytic clearance (core spatial.rs) shrinks every point of the shaft
  within the bore's radius, flats included. Read, not yet run.
  **Layman:** Reports parts that touch on a flat or a key.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — A tight fit can read as clear.

- ✅ [FORMA-0091] **Write a multi-colour solid to 3MF as a closed mesh.**
  crates/sculta-print/src/export_3mf.rs writes one object per material, each
  with only that material's faces. Reproduced 2026-12-24: a cube with one red
  face gives two objects with 4 open edges each. Recommended: split only when
  every colour group is closed by itself, otherwise write one mesh with a
  material per triangle. Check in a real slicer that the colours still map to
  filaments, and correct the blueprint section that prescribes the split.
  Waiting-on: user (may PrusaSlicer be installed to test this,
  2026-12-24). Recommended: yes. No slicer is on this machine, and a
  change that is not checked in one could lose the colours of prints
  that work today.
  User decision 2026-12-24: install PrusaSlicer and test 3MF colours in
  it. No longer waiting on the user.
  2026-12-26: done; three test files slice in PrusaSlicer 2.9.8 with
  every colour. Not tried in Bambu Studio or OrcaSlicer.
  **Layman:** Exports models with several colours that slicers accept without repair.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — A two-colour solid is written as open shells, which slicers must repair or may refuse.

- ✅ [FORMA-0092] **Read text3d() fonts in the npm tools.**
  bin/sculta.mjs and bin/sculta-mcp.mjs preloaded load() files but not fonts.
  Reproduced 2026-12-24: text3d("Ab", font="ok.ttf") works natively and fails
  under npm. A font name built at run time is still not found.
  **Layman:** Lets the npm version write text in your own fonts.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Custom fonts always fail in the npm tools.

- ✅ [FORMA-0093] **Turn a compact-dialect arc in place.**
  The compact arc applies its rotation about the origin after placing the arc
  (sculta-lang compact.rs), the fault FORMA-0075 fixes in the pipe dialect.
  Read, not yet run.
  **Layman:** Makes arcs in the compact dialect stay where they were put.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 4 — Only scripts in the compact dialect.

- ✅ [FORMA-0094] **Write a card()'s picture the right way up.**
  card() and poly2d() stored v growing downwards, but the exporters expect it upwards (core flat.rs, export.rs). Reproduced 2026-12-24: the top edge of card(1,1) has v=1 in the .glb.
  **Layman:** Shows leaves, grass and signs made with card() the right way up in a game.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 1 — Every card is upside down in every file.

- ✅ [FORMA-0095] **Give TANGENT.w the sign glTF asks for.**
  compute_group_tangents (core export.rs) gave the opposite sign for every part with texture coordinates; sculta-texture has it right. Reproduced 2026-12-24 on card(1,1).
  **Layman:** Makes bumps look raised instead of dented.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — Wrong light on every bump map made from the exported tangents.

- ✅ [FORMA-0096] **Say when a smooth blend would lose a thin wall.**
  smooth_boolean (core sdf_blend.rs) samples on a grid. Reproduced 2026-12-24: a 10 x 10 x 0.04 plate with smooth_add of a peg gives only the peg.
  **Layman:** Stops thin plates silently vanishing in smooth joins.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 2 — A part disappears with no message.

- ✅ [FORMA-0097] **Keep hole rims out of every rim bevel.**
  outer_rim, top_rim and bottom_rim skip hole rims only on plain prisms. Reproduced 2026-12-24 with a blind pocket.
  **Layman:** Leaves the edges of holes alone when you round the outside.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Bevels an edge that was to stay sharp.

- ✅ [FORMA-0098] **Let on(face) select edges in a pipe script.**
  bevel(on(top), w) gives 'on(): expected mesh' (lang pipeline.rs); only the quoted form "on:top" works. Reproduced 2026-12-24.
  **Layman:** Makes a documented way of choosing edges work.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — A documented selector gives an error.

- ✅ [FORMA-0099] **Export hollow parts to STEP with exact surfaces.**
  One sealed cavity makes the whole part export as flat facets (core export.rs, step_brep.rs has no voids). Read 2026-12-24, not yet run: sphere(10) with sphere(5) cut out.
  2026-12-26: shipped in 21ada970.
  **Layman:** Keeps round surfaces round in CAD files of hollow parts.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Exact CAD surfaces are lost for hollow parts.

- ✅ [FORMA-0100] **Read Blender's messages while it runs.**
  write_fbx and .blend import (core export.rs) read the pipes only after Blender ends, so a full pipe stops it until the time limit. Read 2026-12-24, not yet run.
  **Layman:** Stops long Blender conversions failing for no reason.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — A good conversion can be reported as timed out.

- ✅ [FORMA-0101] **Apply the scene's smoothing to inst() copies in a .glb.**
  Scene export passes named parts through prepare_part but not copies; .obj does both. smooth(35) and joined parts also miss the default. Read 2026-12-24, not yet run.
  **Layman:** Makes copies look the same as the original.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Two formats of one scene look different.

- ✅ [FORMA-0102] **Say when mat() or vcolor() matches no faces.**
  mat("red", faces="topp") succeeds and paints nothing; extrude and inset refuse the same typo (core mesh.rs, ops.rs). Reproduced 2026-12-24.
  **Layman:** Tells you when a misspelt face name means nothing was painted.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Paint is silently not applied.

- ✅ [FORMA-0103] **Read slope() inside between().**
  between(slope(55,90), sides) is split at the comma inside slope() (core selector.rs), so the bevel matches 0 edges. Reproduced 2026-12-24.
  **Layman:** Lets two ways of choosing edges be combined.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 4 — It fails with an error, not a wrong part.

- ✅ [FORMA-0104] **Spread the twist of a closed sweep evenly.**
  make_sweep_advanced (core curves.rs) unwinds the whole twist in the last segment. Read 2026-12-24; the example builds, its shape is not yet measured.
  **Layman:** Makes twisted rings and wreaths come out even.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — A twisted ring comes out pinched.

- ✅ [FORMA-0105] **Refuse a nurbs() weights list of the wrong length.**
  weights=[1] for three points is accepted and padded with 1 (core curves.rs). Reproduced 2026-12-24.
  **Layman:** Reports a mistake instead of drawing a different curve.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 4 — The curve is close, but not the one asked for.

- ✅ [FORMA-0106] **Allow more than 32 holes in extrude2d().**
  40 round holes give 'exceeds maximum of 32 holes' (core curves.rs); grid_on already raises this cap. Reproduced 2026-12-24.
  **Layman:** Lets you make plates with many holes in one step.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — Ordinary perforated plates are refused.

- ✅ [FORMA-0107] **Keep a regpoly2d outline of 12 or more sides flat after a cut.**
  Found by a reader of upstream #917 (2026-12-23) and reproduced on d2e4d0bc: a 16-sided prism, r=50, h=10, with a slot 0.2 mm deep goes from 76536.7 to 77996.1 mm3 instead of losing 20. tag_extrude_2d_loop_surfaces (core curves.rs) cannot tell the outline from a circle. Remember the side count of each regpoly2d in the script and take the cylinder off a closed ring with that many walls. Then answer on #917.
  2026-12-24: onlinegill posted a fix on #917 (branch
  fix/issues-917-912-913, commit 75f18edc) that requires even edges and
  turns of at most 30 degrees. It leaves the 16-sided case open and says
  that needs a polygon flag carried from regpoly2d into extrude2d, which
  is what this item does. When upstream merges either form, expect a
  conflict in tag_extrude_2d_loop_surfaces. Reply on #917 once this is
  pushed, answering both comments.
  **Layman:** Stops a many-sided part growing round when it is cut.
  Kind: fix.
  Source: review-code-2026-12-24.
  Priority: 3 — A cut adds material to a flat-sided part.

- ✅ [FORMA-0108] **Merge upstream 0.4.8 (b766d5b3).**
  Merged with the review fixes on branch wip-merge-048; decisions are in the merge commit. Lint passes; tests running 2026-12-24.
  **Layman:** Brings in helical gears, more import formats and faster repeat runs.
  Kind: chore.
  Source: review-code-2026-12-24.
  Priority: 2 — Later features and fixes depend on it.

- ✅ [FORMA-0109] **Merge upstream 0.5.0 (1c43ab1e).**
  Its CI passed 2026-12-24. 81 files, about 46,000 lines added; 17 files conflict, boolean.rs, export.rs and mesh.rs the largest. Adds a vendored C and assembly JPEG library: check its licence and its input limits. Start after 0.4.8 is pushed.
  2026-12-26: merged with 0.5.1 (6b63c235) on top. The JPEG encoder is
  MIT licensed, off by default, only writes images and stops at 2048 px
  a side. Upstream's shortcut routes skipped some of the fork's checks;
  they make them again.
  **Layman:** Makes cuts, previews and exports faster, and adds conditions to scripts.
  Kind: chore.
  Source: review-code-2026-12-24.
  Priority: 3 — Large speed gain, but it overlaps most of the fork's fixes.

## FP03 — Back within the author's limits

- ✅ [FORMA-0110] **Bring the program and the WASM file back under the author's size limits.**
  CONTRIBUTING.md rule 1 allows 7,800,000 bytes for the native program and
  3,200,000 for wasm/sculta.wasm. On 2026-12-26 the fork had 7,924,952 and
  3,260,637, and its scripts/check_budgets.py was raised to 8,200,000 and
  3,400,000. Upstream's own wasm at v0.5.1 is 3,333,279, over its limit too.
  Measure where the bytes go, cut, then put the author's two numbers back in
  check_budgets.py.
  2026-12-26: shipped in d5fdaa27. Program 7,551,592 bytes, WASM
  3,183,845; the author's two limits are back.
  **Layman:** Makes Sculta small again, as its author asks, without losing features.
  Kind: optimize.
  Source: user-request-2026-12-26.
  Priority: 2 — The author set the limit and the fork moved it.

- 📋 [FORMA-0111] **Keep the core within the author's limits as features are added.**
  New features go in an add-on crate unless they are small and general
  (CONTRIBUTING.md rule 4). The gate already fails past the numbers in
  check_budgets.py; with the author's numbers back, no change may raise them.
  Each core item in FP04 states what it added in bytes.
  **Layman:** Stops the fork from drifting away from the author's rules again.
  Kind: chore.
  Source: user-request-2026-12-26.
  Priority: 3 — Follows from the item above.

## FP04 — Catching up with Blender and similar tools

Checked against Blender's manual and the documentation of OpenSCAD, BOSL2,
build123d, Zoo, Manifold, trimesh and gltf-transform on 2026-12-26. Each gap
was run or searched for in Sculta first.

- ✅ [FORMA-0112] **Document the commands the built-in help never mentions.**
  Run 2026-12-26: hull, heightfield, include, slope, box_uv, grid_on, merge,
  capsule, ellipsoid, load_csv, conform, nurbs_surface, bevel_gear, worm,
  scatter options and more work but appear in no `sculta spec` text; nor do
  tag selectors or their and/or/not forms. Put them in topic pages, so the
  always-sent text and the MCP tool list do not grow, and add a test that
  every accepted command is named somewhere. Let a topic also be a command
  name, answering with that command's usage (Blender's own MCP server has a
  searchable manual).
  Shipped 2026-12-26. Correction: face and edge selectors joined with
  and/or/not have no script form; only assert takes them.
  **Layman:** An AI can only use what the help tells it about; dozens of working commands are hidden.
  Kind: doc.
  Source: user-request-2026-12-26.
  Priority: 1 — Cheapest gain: the features already exist.

- 📋 [FORMA-0113] **Allow a loose solid inside a hollow part in strict mode.**
  Run 2026-12-26: sphere(10) | cut(sphere(7)) | add(sphere(3)) is refused as
  "3 components overlap" though the ball touches nothing. The check (core
  scene.rs) should compare a solid with the material around it, not with the
  filled outer shell.
  **Layman:** A ball in a cage or a rattle is refused today, though nothing touches.
  Kind: fix.
  Source: user-request-2026-12-26.
  Priority: 3 — A wrong refusal, but in a rare shape.

- 📋 [FORMA-0114] **Turn a profile through part of a circle, or along a rising spiral.**
  revolve() has no angle: it always goes the full circle (run 2026-12-26).
  Blender's Screw modifier has angle and rise. Add angle= and rise= to
  revolve(), with flat end caps.
  **Layman:** Makes pipe bends, arches, springs and spiral stairs from any outline.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 2 — Common shape, small change.

- 📋 [FORMA-0115] **Place copies along a path, turned to follow it.**
  inst() takes positions and rotations but nothing works them out from a
  curve. Blender has Curve to Points, BOSL2 path_copies. Add along=path with
  n= or spacing= to inst(); copies stay instances.
  **Layman:** Makes fences, chains, rivet lines and track links in one line.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 2 — Often needed for game scenery.

- 📋 [FORMA-0116] **Give a tube a different thickness at each point.**
  tube(r=[...]) is refused with "expected number"; sweep(scales=) covers a
  single rail only (run 2026-12-26). Blender's Skin modifier also joins
  branches: a second step, in an add-on if it is large.
  **Layman:** Makes branches, tentacles, horns and roots that thicken and thin.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 3 — sweep(scales=) covers part of it.

- 📋 [FORMA-0117] **Set script values from outside, and keep named sets of them.**
  sculta eval has no -D option (run 2026-12-26). OpenSCAD has -D name=value and
  saved parameter sets. Add -D and a JSON file of sets to the CLI; over MCP a
  second eval call that changes a value already works.
  **Layman:** Makes ten variants of a crate or rock from one script without editing it.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 2 — Saves tokens on every variant.

- 📋 [FORMA-0118] **Pick faces and edges by measure and order.**
  Selectors know directions, tags, extremes and slope. build123d and Zoo also
  pick by length, area, position and shape, sorted, with first or last n. Add
  these to the existing selector grammar (core selector.rs).
  **Layman:** Lets a script say 'the longest edge' or 'the two highest faces' instead of guessing.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 3 — Tags and and/or/not already cover many cases.

- 📋 [FORMA-0119] **Compare two versions of a part.**
  eval reports sizes and volume after an edit, not where material changed.
  agentcad reports shared, added and removed volume. Do it with the boolean
  engine from a checkpoint, as an option of inspect, so there stay 4 tools.
  **Layman:** Shows exactly what an edit added, removed or broke, without a new picture.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 3 — Helps an AI check its own edit cheaply.

- 📋 [FORMA-0120] **Control texture seams, detail level and shared texture space.**
  unwrap() takes only angle and margin; box_uv() is the one projection. Blender
  has chosen seams, cylinder and sphere projection, equal picture detail per
  metre, and identical pieces sharing one patch. Needed before baking pays
  off (FORMA-0013).
  **Layman:** Textures come out evenly sharp, with seams where they do not show.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 2 — Texturing is a main goal of the fork.

- 📋 [FORMA-0121] **Join parts by named connection points.**
  on(), align() and pivot() exist. build123d joints and BOSL2 attachments let a
  part carry named points with a direction, and mate two of them; hinges keep
  their axis, which swing_clear() could then use.
  **Layman:** Puts a wheel on an axle by name instead of by worked-out numbers.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 3 — Fewer placement mistakes by an AI.

- 📋 [FORMA-0122] **Add see-through and face-direction preview views.**
  --mode has shaded, section, wire and scale. Blender's viewport also has X-ray
  and red back faces. Flat cards are where a wrong side matters most.
  **Layman:** Shows hidden parts and inside-out faces at a glance.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Strict mode already refuses inside-out solids.

- 📋 [FORMA-0123] **Report the centre of mass and inertia of a part.**
  volume() exists; centroid() is an unknown function (run 2026-12-26). trimesh
  reports both. Add mass_center(part) and inertia to features(part).
  **Layman:** Gives a game's physics the right balance point for a prop.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Small; useful for physics props.

- 📋 [FORMA-0124] **Break a solid into pieces.**
  bisect() makes one cut at a time. Blender has Cell Fracture. Cut by cells
  around scattered points in the game-asset add-on (FORMA-0018).
  **Layman:** Makes rubble, broken pots and walls that can be destroyed.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Wanted by games, but no project has asked yet.

- 📋 [FORMA-0125] **Order and compress meshes and textures for fast drawing.**
  GLB output drops duplicates but does not order triangles for the graphics
  card, compress meshes (EXT_meshopt_compression) or write KTX2 textures.
  gltf-transform and meshoptimizer do. Goes in the game-asset add-on; check
  which of them our games can read first.
  **Layman:** Models load faster and use less video memory.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Depends on what each engine reads.

- 📋 [FORMA-0126] **Turn a picture into a raised surface.**
  heightfield() takes typed numbers only; core reads no pictures. OpenSCAD's
  surface() does. Goes in sculta-texture, which already reads PNG and JPEG.
  **Layman:** Makes terrain or an embossed logo from an image.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Small, and the parts exist.

- 📋 [FORMA-0127] **Cover a surface with a repeated raised pattern.**
  map_surface() wraps a detail mesh made by hand. BOSL2 has named textures for
  swept and turned surfaces. Offer them as macros in an includable file
  first; that costs the core nothing.
  **Layman:** Real bricks, planks, treads or knurling in one line.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — map_surface() does it with more typing.

- 📋 [FORMA-0128] **Build shapes from a formula.**
  remesh() and smooth_add() already hold a distance-field mesher, but no script
  formula reaches it. Manifold and libfive have this. Add-on.
  **Layman:** Makes lattices and sponge-like shapes that cannot be cut from blocks.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 5 — No project needs it yet.

- 📋 [FORMA-0129] **Write FBX without Blender.**
  FBX export goes through an installed Blender (core write_fbx_from_glb_bytes).
  Add-on; the format has no public specification, so test against real tools.
  **Layman:** Lets older game tools that only read FBX take Sculta models directly.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Works today where Blender is installed.

- 📋 [FORMA-0130] **Give a Sculta model bones and animation clips.**
  Sculta writes still models; only build and turntable animations exist. Upstream
  PR #250 animates one character of its own and offers no way to attach bones
  to a script's parts. Start without skinning: a small file names the bones,
  the parts each one moves and the key poses, and an add-on writes them as
  node animation in the GLB. Smooth skinning comes after that works.
  **Layman:** A door that opens or a character that walks, made in Sculta and played in a game.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 3 — The largest gap for games; sculta-rig can already check the result.

- 📋 [FORMA-0131] **Paint a texture recipe onto the shape of a model.**
  sculta-recipes makes repeating pictures and refuses recipes that read the
  model's shape (edge, wpos, n, ao). Upstream PR #335 bakes those straight
  onto the surface, with changes to the core. Find out first whether the
  add-on can do it from a finished GLB, which would cost the core nothing.
  **Layman:** Worn edges, dirt in corners and moss on top, placed by the shape itself.
  Kind: feature.
  Source: user-request-2026-12-26.
  Priority: 4 — Repeating pictures cover most needs, and this needs core changes.
