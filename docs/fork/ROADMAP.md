<!-- ants-roadmap-format: 1 -->
<!-- Generated from the Ants Terminal roadmap store. Edit it with roadmap_log; hand edits are discarded by the next write. -->
<!-- ants-roadmap-id-high-water: FORMA=3 -->
# Forma (fork) — Roadmap

Work on the milnet01/forma fork only. The author's roadmap is the root `ROADMAP.md`.

## FP01 — Texture add-on and first fixes

- ✅ [FORMA-0001] **Texture add-on crate for Forma.**
  Opt-in workspace crate, excluded from default-members, so upstream core keeps 0 bytes and 0 tokens (CONTRIBUTING.md rule 4). Covers image textures (baseColorTexture), alpha MASK, tiling PBR maps (normal, roughness/ORM, emissive) and small label decals, exported in .glb. Needs from RetroDB, Vestige, UT Ants and DOOM Ants (replies 2026-12-07). Needs a spec first.
  Spec gated by review-contract on 2026-12-07: 2 loops (the cap for a
  spec), 17 verified findings, all fixed; Status set to accepted. Loop
  log: docs/reviews/FORMA-0001-texture-addon-loop-log.md. Loop 2's fixes
  were read by no lane; the build is their reader. One open question for
  the build: under --scene, do instances that share a re-UV'd prototype
  export with the new UVs?
  Built 2026-12-07 on branch forma-0001-texture-addon:
  crates/forma-texture (CLI, MCP server, preview); 29 cargo tests and 3
  MCP e2e tests green; every invariant test seen red against a plain-GLB
  stub. Under --scene, instances share their prototype's new UVs (spec
  §4.2). Open: merge into ants-integration; the Vestige and DOOM Ants
  questions in spec §14.
  **Layman:** Lets Forma models carry real textures: pictures, labels, see-through cut-outs and surface detail.
  Kind: implement.
  Source: user.

- 📋 [FORMA-0002] **Limit native load() and import() reads to the MCP --root folders.**
  PR #273 limits writes only; native forma-mcp still reads any .obj/.stl/.glb named in load(). Follow-up 1 in upstream issue #272. Fix with a test, then offer upstream.
  **Layman:** Stops an agent from pulling model files from anywhere on the computer into a scene.
  Kind: fix.
  Source: planned.

- 📋 [FORMA-0003] **Add a local gate script that pushes run first.**
  The pre-push hook reports no local gate (git config ants.gate.command unset). Add scripts/local-ci.sh running the ci.yml jobs we can run here (clippy -D warnings, workspace tests, wasm smoke, local path guard), set ants.gate.command, per local-gate.md.
  Share the machine (coding.md § 6, 2026-12-07): the gate script runs
  cargo with -j 4 and any pytest with -n 4, under quiet-machine.
  **Layman:** Makes every push run the same checks GitHub would, on this machine first.
  Kind: implement.
  Source: planned.
