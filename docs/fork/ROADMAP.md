<!-- ants-roadmap-format: 1 -->
<!-- Generated from the Ants Terminal roadmap store. Edit it with roadmap_log; hand edits are discarded by the next write. -->
<!-- ants-roadmap-id-high-water: FORMA=3 -->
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
  switch file loads off, as forma-texture does. Upstream PR not yet offered.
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
