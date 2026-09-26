# [Headless H15 · M1] Recover and reconcile interrupted executions without replaying effects

<!-- rushdino-headless-adr0006:H15 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§9, 11; appendix §5. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #99 (H09): Interact with process sessions and stop every owned descendant
- #100 (H10): Resolve durable command approvals from the desktop

## Outcome and scope

Implement startup recovery, credential revocation and operator/supervisor-only execution.reconcile with expected versions, evidence validation and append-only dispositions. Reuse existing Plan settlement rules for Plan-owned effects.

## Acceptance criteria

- [ ] Restart reattaches only to verifiably owned supervisor/process identity; PID alone cannot claim a process and unproven interruption stays unknown.
- [ ] Supported evidence can confirm outcome or abandon as failed/abandoned_unknown; unsupported success is rejected and reconciliation never relaunches work.
- [ ] Original uncertainty and cost evidence remain; missing usage stays conservatively reserved/charged rather than zero.
- [ ] Slots/parent progression stay blocked while descendants may still act; settled tasks return awaiting_agent, not automatically succeeded.
- [ ] Task principals cannot reconcile or revive revoked credentials; repeated/stale resolutions are idempotent/conflicted as appropriate.

## Verification coverage

A15, A29 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server startup and commands recovery/reconciliation, security task credentials, durable receipts/ledger, CLI operator controls.

## Out of scope

Exactly-once external effects or automatic retry of unknown operations.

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

## Supervisor recovery contract — 2026-09-26

Follow #139 §§5–8. This issue owns restart/reconciliation integration with #98's durable intent, receipts and protected Supervisor journal.

- [ ] Fault before/after intent, domain registration, spawn, acknowledgement and terminal persistence; startup never launches a pending intent to compensate for a lost reply.
- [ ] Authenticate server/Supervisor/host boot generations and domain identity; stale/reused/cross-task handles cannot adopt or signal another execution. Revoke old worker credentials.
- [ ] Recover observation and cleanup for an already-stopping M1 execution; never silently revive it after controller loss. No implicit background continuation.
- [ ] Treat root exit, EOF, heartbeat loss, missing journal and absence in a PID scan as insufficient cleanup proof. Corrupt/full journal or missing durable evidence preserves uncertainty and reservations.
- [ ] Host reboot permits old host-process stoppage evidence while preserving unknown earlier effects; old handles cannot address new PIDs. Reconcile records evidence and disposition without replay or erasing history.
- [ ] Abandoning uncertain effects does not release slots or advance the parent while any process may act. Tests preserve an unrelated sentinel and check desktop-visible states via #106.
