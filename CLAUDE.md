# Forma fork — session rules

Fork-only file: the upstream author's instructions are in `AGENTS.md`.
Fork work is tracked in `docs/fork/ROADMAP.md`.

## Peer review of every change (user, 2026-12-07)

Every code or document change in this repository is reviewed by another
Claude session running on this machine before it is pushed to
`ants-integration`.

- Find reviewers with `ListAgents`. Prefer a session whose project uses
  Forma (Vestige, DOOM Ants, RetroDB, UT Ants, UT MonsterHunt, Games Hub);
  otherwise any idle session. The author never reviews its own change.
- Send each reviewer the commit range and what to look at with
  `SendMessage`, in one message per reviewer.
- Fix or answer each finding before the push, and name the reviewers in the
  commit body.
- When no other session is running, commit locally and wait; do not push.
