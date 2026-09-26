# [Headless H30 · M5] Opt into background work and recover it from the desktop

<!-- rushdino-headless-adr0006:H30 -->

Status: blocked
Milestone: M5
Ticket kind: implementation and qualification

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§13–15. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #119 (H29): Enforce one runtime owner across desktop and background service
- #106 (H16): Inspect nested command executions and evidence in desktop traces
- #100 (H10): Resolve durable command approvals from the desktop

## Outcome and scope

Add desktop background opt-in, attach/detach behavior and explicit return to desktop-managed mode. Package the supported service and run restart/approval/unknown-outcome E2E against a temporary home.

## Acceptance criteria

- [ ] Background starts only after explicit operator opt-in; closing the app detaches while accepted work continues and stays discoverable.
- [ ] Reconnect restores Activity, execution events/artifacts and the same pending approvals with their original deadlines.
- [ ] Service restart preserves unknown holds and requires explicit reconciliation; no interrupted process/script is automatically replayed.
- [ ] Switching back performs the verified ownership transfer; concurrent launches still dispatch exactly once.
- [ ] Rust/Swift/packaged smoke gates pass and A25/A26 evidence includes fixture state, owner/process identities, receipts, cleanup and replay instructions.

## Verification coverage

A25, A26, A13, A29 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

macos settings/server lifecycle/Activity/Decisions, server service startup/recovery, scripts packaging and E2E.

## Out of scope

Remote multi-user service hosting or changing default desktop-managed behavior.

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
