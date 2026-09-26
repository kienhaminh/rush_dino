# [Headless H29 · M5] Enforce one runtime owner across desktop and background service

<!-- rushdino-headless-adr0006:H29 -->

Status: blocked
Milestone: M5
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §13. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #118 (H28): Validate packaged macOS background service ownership and helper lifecycle
- #105 (H15): Recover and reconcile interrupted executions without replaying effects
- #84: [P1-C2] Kill switch and auto-pause of failing cron jobs and Agents

## Outcome and scope

Productionize the validated owner discovery/attachment and stop-before-start handoff with the existing dispatcher lock. Extend operator stop, crash recovery and kill-switch startup order to command tasks and contained helpers.

## Acceptance criteria

- [ ] Concurrent desktop/service starts produce exactly one dispatcher; the other attaches or returns an explicit ownership conflict.
- [ ] Owner identity includes runtime home/database and authenticated process/service provenance; stale PID/lock evidence cannot create dual dispatch.
- [ ] Transfer cancels/settles active work according to recorded policy before releasing ownership; cleanup uncertainty prevents unsafe transfer.
- [ ] Restart restores persisted kill switch before dispatch and reuses recovery receipts without repeating effects.

## Verification coverage

A26, A08 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

server main/startup/dispatcher lock and commands recovery, CLI service lifecycle, macos server attachment, service scripts.

## Out of scope

Desktop settings rollout, forcing ownership takeover or introducing a second Plan dispatcher.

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
