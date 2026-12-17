# Agent notes

Project settings for the shared agents in `~/.claude/agents/`. Each agent reads only its own section.

## fixer

- Defaults: Workspace worktree, Commit yes, Build yes.
- Gate: `scripts/local-ci.sh`. It runs clippy with `-D warnings` and `cargo test --profile ci`. Run it as `quiet-machine run <reason> -- scripts/local-ci.sh`.
- clippy denies `unwrap()` outside `#[test]` functions; use `expect("why")` or `?`.
- Never run `cargo fmt`.
- Never edit `docs/fork/ROADMAP.md` directly; roadmap edits go through the Ants `roadmap_log` verb, and only when the brief asks.
- A change built on a patch someone posted upstream adds `Co-authored-by: <name> <ID+login@users.noreply.github.com>`, with the ID from `gh api users/<login> --jq .id`. Never a personal email.
- Commit messages follow `CLAUDE.md` § Review of every change.

## doc-fixer

- Never edit `docs/fork/ROADMAP.md` directly; use `roadmap_log`.
- `AGENTS.md` is the upstream author's file: leave it alone unless the brief names it.
