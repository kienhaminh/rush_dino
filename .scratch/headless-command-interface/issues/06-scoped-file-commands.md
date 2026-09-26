# [Headless H06 · M1] Read and edit project files with grants and optimistic digests

<!-- rushdino-headless-adr0006:H06 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§7, 10; appendix §2. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #95 (H05): Admit scoped tasks and recover request identities across lost replies

## Outcome and scope

Deliver files.find/search/read/write/patch through the shared adapters and race-resistant resource enforcement. Extract existing cohesive file operations where useful; command-enabled tasks must route relevant legacy file operations through this policy or have them disabled.

## Acceptance criteria

- [ ] Authorized literal search, paginated read, createOnly write and exact-text patch work by CLI and command tool with equivalent digests/results.
- [ ] Stale expectedDigest, ambiguous matches and missing/ungranted parents fail before a write; a single successful file replacement is atomic.
- [ ] Relative/absolute traversal, escaping symlinks, identity races and protected paths cannot modify or expose out-of-grant data.
- [ ] Concurrent duplicate writes yield one effect and durable outcome; interrupted/uncertain external effects are represented without whole-operation replay.
- [ ] An agent in command mode cannot bypass checks through an existing file tool.

## Verification coverage

A01, A04, A06, A11 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server commands/files, crates/security path operations, crates/agent/src/tools/file_*.rs, glob_search.rs, grep_search.rs, CLI bindings.

## Out of scope

Implicit delete/chmod/mkdir trees, regex interpretation or process sandbox implementation.

## Merged-dev implementation baseline

Revalidated against `abaa491604c7e2341308c88e649a24f9e42d507f` (PR #89). The source links above preserve the accepted design snapshot; apply these current-code facts when implementing it:

- Migrations use UTC timestamp filenames after `20260925172557_baseline.sql`; pre-baseline databases are backed up and rebuilt by `db::open_and_migrate`, not converted in place.
- Plan persistence uses `works`, `work_*`, and `workflow_*`; the service/API modules are `plan_service.rs` and `plans_api.rs`.
- Existing Plan tool reads include `nodes`, `node_attempts`, and cursor-based `events`. Reuse them while enforcing task grants independently of the desktop operator's broader view.
- Project conversation binding, PM authority, Playbook constraints, general spans, Epoch snapshots, command runtime and JEV Choice execution remain prerequisites, not delivered by this merge.

## Implementation and evidence rules

- Read repository AGENTS.md and the linked contracts before editing. Use a fresh worktree from current dev; verify the Plan/ADR baseline and prerequisite changes have landed rather than copying stale branch code.
- Write the scenario and expected failures before production changes. Prefer E2E through production build_app, real migrations/listeners, fixture credentials and a temporary RUSHDINO_HOME. Do not mock authorization, filesystem effects or the process supervisor; recorded external-provider responses are allowed at HTTP boundaries.
- Keep each PR to this vertical slice. Name new migrations `<UTC YYYYMMDDHHMMSS>_description.sql` (the current `sqlx migrate add` format), one semantic change per file; never edit merged migrations. Extend the supported baseline schema and existing `works`/`work_*`/`workflow_*` Plan tables. Preserve concurrent edits; coordinate shared registration, startup and macOS model files with prerequisite owners.
- Retain evidence outside cleaned temporary homes: environment/commit/backend/model/catalog manifest, redacted events/receipts, relevant before/after digests and diff, check/cleanup output, SHA-256 checksums and one replay instruction.
- For production changes run cargo check --workspace, cargo clippy --workspace -- -D warnings, cargo test --workspace and format touched crates only. Run swift test and packaged smoke when desktop/helper packaging changes. Validation/planning-only tickets report their applicable checks and limits instead of claiming an implementation gate.
