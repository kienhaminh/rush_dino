# [Headless H18 · M2] Observe typed JEV choices over documented immutable candidates

<!-- rushdino-headless-adr0006:H18 -->

Status: blocked
Milestone: M2
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§5, 8 controller, 11, 15. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #107 (H17): Qualify the complete coding command path with reproducible E2E evidence

## Outcome and scope

Extend JevClient Choice without changing memory Noul semantics. Add task-local immutable candidates, authoritative decision snapshots, bounded scope routing/shortlists, eligibility checks and recorded observe-mode decisions with resolved model/policy/catalog hashes and usage.

## Acceptance criteria

- [ ] Built-in commands and agent proposals bind validated args/script hashes, resources and preconditions; unavailable/unauthorized commands never enter the eligible set.
- [ ] Malformed answer type, unknown option, non-finite/inconsistent probability distribution, low confidence, unrelated scope and no-match all yield explicit outcomes without dispatch.
- [ ] Provider timeout/outage/retries are bounded; unknown billable usage keeps its reservation and existing memory ranking behavior remains unchanged.
- [ ] Observe mode records choice/distribution, state and candidate hashes, usage, fallback reason and trace evidence but executes no JEV-selected effect.
- [ ] Live grant/resource changes invalidate stale decisions; untrusted descriptions cannot supply authority or arbitrary executable content.

## Verification coverage

A16, A17, A18 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/common/src/jev.rs, server commands candidates/state/decisions, accounting, desktop decision trace extension.

## Out of scope

Auto execution, copying memory-selection thresholds or broadening candidate permissions.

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
