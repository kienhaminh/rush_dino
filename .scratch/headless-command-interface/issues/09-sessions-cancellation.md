# [Headless H09 · M1] Interact with process sessions and stop every owned descendant

<!-- rushdino-headless-adr0006:H09 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§7, 9; appendix §§4–5. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #98 (H08): Launch contained processes with durable handles and receipts

## Outcome and scope

Add exec.process session mode, execution.input/cancel and shared stop propagation for timeout, grant revocation, parent abort and kill switch. Persist session identity, input sequence and terminal cleanup evidence.

## Acceptance criteria

- [ ] Piped stdin/stdout/stderr sessions retain the same owned handle across input and repeated bounded waits; closed/expired/cross-task input is rejected.
- [ ] Cancel blocks new admissions, closes sessions and terminates children/grandchildren after bounded grace; no cancelled success is returned while effects may continue.
- [ ] Expiry, parent abort, grant revocation and #84 engagement use the same cleanup path; process slots are not released without confirmed termination.
- [ ] Output flood/session input and process count limits are enforced; PTY-only programs receive the documented unsupported mode.

## Verification coverage

A07, A08, A10 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server commands sessions/lifecycle/supervisor, agent run abort integration, CLI execution commands.

## Out of scope

PTY support, implicit new task budgets and independent recovery reconciliation.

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

## Supervisor sessions and stop contract — 2026-09-26

Follow #139 §§5–8 and its lifetime acceptance. #98 owns the qualified helper/launch path; this issue owns session input and shared stop behavior.

- [ ] Fence new launch/input on cancel, expiry, revocation, parent abort or #84; all triggers use the same qualified domain stop path and explicit reason.
- [ ] Input retry is idempotent by request/sequence; malformed or saturated channels and output flood do not delay control. Wait timeout and CLI disconnect do not extend execution deadlines.
- [ ] Keep cancel_requested/cleanup stopping until positive complete-domain termination evidence exists. On failure expose unconfirmed cleanup/unknown as appropriate, retain slots and block task continuation.
- [ ] Exercise detached/direct-spawn children, noncooperative signals and fork-vs-stop races through the real command API. Stop one domain while another and an unrelated sentinel survive.
- [ ] Server-loss detection, deadlines and sleep/resume follow the bounds qualified in #92; a heartbeat cannot revive expired or stopping work. Actual owner-death behavior must retain the #142 guarantees.

Stop confirmation and business effect outcome are separate; completed writes are not rolled back. This issue does not enable background service mode.
