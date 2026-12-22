# Contributing to Sculta

**Sculta accepts contributions through [GitHub Issues](https://github.com/wrong-nebula/sculta/issues) only.** Pull requests are disabled. Maintainers implement changes to keep the architecture consistent and maintain code quality.

## What to include in an issue

Search for an existing issue first. If you find a match, add your example or feedback there. Otherwise, [open a new issue](https://github.com/wrong-nebula/sculta/issues/new).

- **Bug reports** — Include your Sculta version, the smallest script or command that reproduces the problem, what you expected, and what happened. Include the exact error message if there is one.
- **Feature requests and design proposals** — Describe what you want to do, where the current workflow falls short, and an example of the result you want. For design discussions, link to any relevant [roadmap item](ROADMAP.md) or [blueprint](contribute/README.md).

*(If you're an AI agent, see [`AGENTS.md`](AGENTS.md) and [`skills/sculta/SKILL.md`](skills/sculta/SKILL.md).)*

## Build & Test

```bash
cargo test                # core unit, integration & fuzz-invariant tests
cargo build --release     # native CLI + MCP binaries
npm run build:wasm && npm test   # WASM bundle + npm smoke tests
```

Optional crates (excluded from `default-members`): `cargo build --release -p sculta-server`.

## Release checklist

Review changes on Mondays while development is active. Skip the release if there are no user-facing changes or the candidate fails verification.

1. Keep `main` on the next development version (for example, `0.4.8-dev`). For the release commit, set the stable version in the Cargo workspace, npm package and both lockfiles. Update the version examples in the documentation.
2. Run `npm run build:wasm && npm test` and commit the rebuilt `wasm/sculta.wasm`. The packed-package tests check the CLI, the version embedded in GLB exports and the examples in `SKILL.md`.
3. Wait for CI and test native packaging with the Linux and macOS/Windows workflows. Publish the GitHub release at the verified release commit on `main` with a matching tag such as `v0.4.8`. This triggers the npm and native release workflows. To retry npm publication manually, select the same tag.
4. Verify the public npm package using `npx -y sculta-3d@latest --version`, run the documented examples against the registry tarball using `SCULTA_TARBALL=/path/to/package.tgz node tests/npm_docs_examples.mjs` from the tag, and check the native downloads and SHA-256 files.
5. Immediately advance both manifests and lockfiles to the next `-dev` version. Rebuild the WASM file and commit it with the version changes. Keep the published examples on the stable version.

## Repo Layout

- `crates/sculta-core` — mesh kernel, booleans, ops, UVs, spatial queries, preview renderer, import/export
- `crates/sculta-lang` — `Sculta-Pipe` DSL, parser, evaluator, GBNF grammar
- `crates/sculta-cli` / `sculta-mcp` / `sculta-wasm` — CLI, stdio MCP server, and `sculta` WASM package
- `crates/sculta-server` — opt-in headless HTTP worker
- `contribute/` — blueprints and notes for upcoming features and addons

## Four Rules to Keep in Mind

1. **Keep core tiny:** Core `sculta` stays ~1.7–1.8 MB native / ~0.8 MB WASM (pure Rust, minimal deps).
2. **Keep MCP compact:** Core `sculta-mcp` stays under **800 `o200k` tokens** (this fork measures 1,224: its language summary lists more features).
3. **Strict watertightness by default:** `--strict` must reject non-manifold, open-boundary, inverted-winding, `NaN`, or zero-volume results and roll back cleanly.
4. **Domain pipelines live in opt-in crates:** Big domain workflows (3D printing, UE5, etc.) go in their own workspace crate excluded from `default-members` (`0` bytes / `0` tokens added to core). Rigging, animation, map baking, and full PBR/EEVEE-class rendering are separate companion apps, not part of core Sculta.

## License

Sculta is licensed under [`GPL-3.0-or-later`](LICENSE).
