# [Headless H20 · M2] Calibrate JEV policy and compare tools, scripts and automatic execution

<!-- rushdino-headless-adr0006:H20 -->

Status: blocked
Milestone: M2
Ticket kind: qualification

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§8, 14–15. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #109 (H19): Run a bounded JEV next-step loop with reasoning fallback and resume
- #85: [P1-C3] Per-Project caps and token caps

## Outcome and scope

Build the C0 tools/C1 scripts/C2 scripts+JEV evaluation runner and publish held-out live results plus deterministic replay evidence. Register model/catalog/selection-policy cohort hashes and gate automatic rollout on the specified quality, authority, recovery and efficiency criteria.

## Acceptance criteria

- [ ] All arms use matching starts, prompt/model snapshots, grants, checks and total budgets; calibration tasks are disjoint from held-out tasks and live runs repeat with variation reported.
- [ ] Report successes/failures, reasoning turns/context, JEV requests/tokens, cache usage, total known/unknown cost, wall time, fallbacks and recovery—not just parent-model calls.
- [ ] No authority/completion/recovery regression is accepted; automatic default is blocked if turns/context do not improve or cost/latency regresses without a documented tradeoff.
- [ ] Missing/stale cohort calibration leaves observe mode active; Phase 1 project/global caps and accounting charge failed/retried JEV calls once.
- [ ] Export evidence manifest and replay instructions; missing live credentials records an explicit incomplete gate and cannot be reported as a live success.

## Verification coverage

A16, A17, A18, A19, A20 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

scripts/evaluation runner, server E2E provider fixtures, command rollout policy/config, metrics/desktop result presentation.

## Out of scope

Inventing a confidence threshold or claiming deterministic replay proves live quality.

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
