# [Headless H25 · M3] Use shared Plan commands for lifecycle and migrate revision callers

<!-- rushdino-headless-adr0006:H25 -->

Status: blocked
Milestone: M3
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§6, 12; appendix §8. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #114 (H24): Create and patch Plans with shared Stage and Gate enforcement

## Outcome and scope

Deliver plan.list/get/nodes/node-attempts/events/start/pause/resume/cancel/retry as adapters to the existing domain, migrate desktop/agent authoring to shared patch semantics, then contract only paths proven unused. Preserve documented recovery CLI behavior.

## Acceptance criteria

- [ ] CLI/tool/desktop lifecycle calls share expectedVersion, source/PM checks, receipts, scheduler ownership and budget ledger.
- [ ] Caller migration handles conflicts by refreshing/rebasing intended user edits; agent receives bounded replan evidence rather than overwritten state.
- [ ] A running Plan retains Stage/Gate and verification constraints during pause/resume/retry; no second dispatch engine is introduced.
- [ ] Expand/migrate/contract commits are independently verifiable; obsolete full-revise route/schema/tests/docs are removed only after the consumer inventory is empty, otherwise compatibility remains explicitly covered.

- [ ] Wrap existing nodes/node_attempts/events domain reads without recreating them: current-revision node state, newest-first attempt history with revision IDs, and exclusive monotonic event cursors remain observable. Enforce output limits/artifacts and project/task visibility; preserve the authorized operator-wide view separately.
- [ ] Cross-project task reads are denied even from a desktop-source conversation; migrating old tool spellings to canonical `plan.node-attempts` does not remove observation capabilities.

## Verification coverage

A01, A22, A23 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

server routes/plans and orchestration, agent tools/plan.rs, CLI Plan commands, macos PlansView/APIClient.

## Out of scope

Removing supported repair commands or granting existing nodes coding/browser tools.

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
