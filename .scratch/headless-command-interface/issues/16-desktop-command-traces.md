# [Headless H16 · M1] Inspect nested command executions and evidence in desktop traces

<!-- rushdino-headless-adr0006:H16 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §11; appendix §§5–7. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #103 (H13): Compose file and process commands in a fresh bounded script worker
- #105 (H15): Recover and reconcile interrupted executions without replaying effects
- #86: [P1-D1] macOS trace panel
- #88: [P1-E] Epoch, prefix digest, and control Spans; cache hit rate metrics

## Outcome and scope

Extend the existing Span store/trace panel and Activity events for command/script/process/task operations, failed children, artifact links and future JEV decision kinds. Persist cursor-based execution events independently of lossy diagnostic Span buffers.

## Acceptance criteria

- [ ] An operator opens a script's parent/child operations, failure evidence, status and remaining wait from Activity without raw JSON or terminal commands.
- [ ] Reconnect from an event cursor yields no missing/duplicate execution steps; dropped diagnostic excerpts never erase authoritative receipts or recovery history.
- [ ] Cross-task artifact/trace access is denied and redacted limits are preserved.
- [ ] Reuse #86/#88 trace hierarchy, Epoch/cost fields and retention pins; no unjoinable command tracing database is introduced.

## Verification coverage

A21, A09 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server commands events/trace integration, ws/routes, macos ChatSocket/APIClient/ToolStepsView and trace panel.

## Out of scope

Reimplementing Phase 1 span store, cache metrics or generic desktop trace UI.

## Merged-dev implementation baseline

Revalidated against `abaa491604c7e2341308c88e649a24f9e42d507f` (PR #89). The source links above preserve the accepted design snapshot; apply these current-code facts when implementing it:

- Migrations use UTC timestamp filenames after `20260925172557_baseline.sql`; pre-baseline databases are backed up and rebuilt by `db::open_and_migrate`, not converted in place.
- Plan persistence uses `works`, `work_*`, and `workflow_*`; the service/API modules are `plan_service.rs` and `plans_api.rs`.
- Existing Plan tool reads include `nodes`, `node_attempts`, and cursor-based `events`. Reuse them while enforcing task grants independently of the desktop operator's broader view.
- Project conversation binding, PM authority, Playbook constraints, general spans, Epoch snapshots, command runtime and JEV Choice execution remain prerequisites, not delivered by this merge.

## Implementation and evidence rules

- Read repository AGENTS.md and the linked contracts before editing. Use the user-selected feature worktree/branch and integrate current dev carefully; verify the Plan/ADR baseline and prerequisite changes have landed rather than copying stale branch code.
- Write the scenario and expected failures before production changes. Prefer E2E through production build_app, real migrations/listeners, fixture credentials and a temporary RUSHDINO_HOME. Do not mock authorization, filesystem effects or the process supervisor; recorded external-provider responses are allowed at HTTP boundaries.
- Keep each PR to this vertical slice. Name new migrations `<UTC YYYYMMDDHHMMSS>_description.sql` (the current `sqlx migrate add` format), one semantic change per file; never edit merged migrations. Extend the supported baseline schema and existing `works`/`work_*`/`workflow_*` Plan tables. Preserve concurrent edits; coordinate shared registration, startup and macOS model files with prerequisite owners.
- Retain evidence outside cleaned temporary homes: environment/commit/backend/model/catalog manifest, redacted events/receipts, relevant before/after digests and diff, check/cleanup output, SHA-256 checksums and one replay instruction.
- For production changes run cargo check --workspace, cargo clippy --workspace -- -D warnings, cargo test --workspace and format touched crates only. Run swift test and packaged smoke when desktop/helper packaging changes. Validation/planning-only tickets report their applicable checks and limits instead of claiming an implementation gate.

<!-- rushdino-seatbelt-supervisor:addendum -->

## Supervisor cleanup visibility — 2026-09-26

Follow #139 §§6–8 and #98/#99/#105 authoritative records. Extend the existing desktop trace/Activity presentation, not a second lifecycle store.

- [ ] Show stop requested, cleanup in progress, confirmed stopped and unconfirmed cleanup distinctly; never display a clean Cancelled result while effects may continue.
- [ ] Keep root exit separate from complete-domain termination and effect outcome; preserved partial effects and unknown status remain inspectable.
- [ ] Expose redacted policy/backend identity, stop reason and evidence/artifact references useful to the operator; do not expose credentials or raw control capabilities.
- [ ] Reconnect/restart preserves these states and evidence; uncertainty does not offer an automatic replay/continue action. Existing #86/#88 gates remain.
