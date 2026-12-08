<!-- ants-roadmap-format: 1 -->
<!-- Generated from the Ants Terminal roadmap store. Edit it with roadmap_log; hand edits are discarded by the next write. -->
<!-- ants-roadmap-id-high-water: FORMA=8 -->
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
  servers sculta and sculta-texture; the forma* ones stay until the
  Forma-using projects confirm. Reviewed by the claude-config session.
  **Layman:** Brings the fork up to date with the original project's new name, Sculta, and updates the tools your other projects use.
  Kind: chore.
  Source: user-2026-12-07.

- ✅ [FORMA-0006] **Offer the tx reset --root fix upstream.**
  Upstream's merged PR #273 rebuilds the scene on tx reset without its
  fs_import_roots, so after a reset load() reads any file again. Fixed in
  the fork by the FORMA-0005 merge, with a test. Offer upstream as one
  small PR with that test, once the user says yes.
  Shipped 2026-12-08: offered as wrong-nebula/sculta#346.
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
  link pointing outside the root, was written outside it.
  **Layman:** Makes the npm version of the Sculta server refuse a blank or missing project folder instead of silently running with no limit.
  Kind: security.
  Source: review-2026-12-08.
