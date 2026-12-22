# Security Policy

## Reporting a Vulnerability

Please report security vulnerabilities privately through GitHub's private vulnerability reporting:

- **Report privately:** <https://github.com/wrong-nebula/sculta/security/advisories/new>

Do **not** open a public GitHub issue for security vulnerabilities.

### What to Include

- Affected Sculta version or commit SHA (and whether native CLI, MCP server, HTTP server, or `sculta-3d` npm/WASM)
- Minimal reproduction steps (script, input mesh/file, or command)
- Observed impact and expected behavior
- Optional suggested fix or mitigation

### Scope

Security reports are in scope for:

- Core workspace crates (`sculta-core`, `sculta-lang`, `sculta-cli`, `sculta-mcp`, `sculta-wasm`, `sculta-server`) and optional crates (`sculta-cad`, `sculta-print`)
- The `sculta-3d` npm package and bundled `wasm/sculta.wasm`
- Release binaries, installer scripts (`scripts/install.sh`, `scripts/install.ps1`), and offline sandbox bundles

Examples of security-relevant findings include `--root` filesystem escapes, crafted-input panics or memory-safety bugs, unbounded attacker-controlled allocations (DoS) in parsers/importers or `sculta-server`, and integrity or supply-chain issues.

---

## Official Distribution Channels

The **only** official sources for Sculta binaries, packages, and source code are:

- **GitHub repository & Releases:** <https://github.com/wrong-nebula/sculta> and <https://github.com/wrong-nebula/sculta/releases> (with published SHA-256 checksums)
- **npm package:** [`sculta-3d`](https://www.npmjs.com/package/sculta-3d)

> [!WARNING]
> Websites outside `github.com/wrong-nebula/sculta` and `npmjs.com/package/sculta-3d` that advertise Sculta downloads — including **`sculta.cc`** — are **not affiliated** with the Sculta project. Do not download or run executables from third-party sites. Always verify release archives against the SHA-256 checksums published on GitHub Releases (the official `scripts/install.sh` and `scripts/install.ps1` installers do this automatically).
