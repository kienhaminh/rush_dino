# [Headless H01 · M0] Validate an isolated ECMAScript worker and host-call bridge

<!-- rushdino-headless-adr0006:H01 -->

Status: validation passed; pending PR review
Milestone: M0
Ticket kind: validation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§4, 8–9, 14. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

None — ready-for-agent.

## Outcome and scope

Run a disposable fresh-process prototype of the proposed QuickJS binding with asynchronous rd.call/rd.emit, immutable JSON input, tracked promises, and supervisor termination. Record exact engine/binding versions, packaging constraints and validated defaults; this is a bounded feasibility gate, not production rollout.

## Acceptance criteria

- [ ] A real coding fixture can await host calls and emit bounded JSON; a second invocation cannot observe variables from the first.
- [ ] CPU loops, memory/stack exhaustion, unresolved host promises and worker crashes produce bounded outcomes while the supervising server remains responsive.
- [ ] No ambient filesystem/network/Node/environment API exists; a caught host-call failure remains visible in supervisor evidence.
- [ ] Publish a reproducible decision artifact with commands, hashes, supported OS/toolchain and pass/fail per requirement; unresolved requirements explicitly block M1.

## Verification coverage

A09, A10 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server (prototype worker), crates/common command boundary, scripts, macOS helper packaging.

## Out of scope

Production command APIs, autonomous JEV selection, and choosing a weaker sandbox to make a prototype pass.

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

## Validation result — PR #122

**Feasibility passed; implementation awaits PR review/merge.** The standalone prototype has 30 passing process cases and pinned source/lock/binary hashes. It now includes a real single-threaded Axum/Tokio supervisor for concurrent health/worker-timeout evidence, distinct from production build_app integration.

[Decision, limits and replay](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h01/decision.md) · [Machine-readable evidence](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h01/evidence.json).

Review corrections cover malformed IPC, SIGTERM across spawn/setup, explicit heap/stack failure classification and reversed host-response ordering. Workspace check/clippy/test passed (403 tests); standalone build/clippy/fmt and process replay passed. Production integration remains blocked by #92. No production handler is registered by this prototype.
