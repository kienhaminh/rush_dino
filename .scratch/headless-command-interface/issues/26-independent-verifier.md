# [Headless H26 · M3] Verify semantic completion with a separately attributed Verifier

<!-- rushdino-headless-adr0006:H26 -->

Status: blocked
Milestone: M3
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§8, 12; ADR 0003. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #115 (H25): Use shared Plan commands for lifecycle and migrate revision callers
- #104 (H14): Verify pinned coding checks against an immutable final snapshot

## Outcome and scope

Connect natural-language task/Plan criteria to a separately configured Verifier with fresh context, evidence/snapshot attribution and no execution authority. Reuse command verification receipts and existing Plan completion transitions.

## Acceptance criteria

- [ ] Semantic criteria invoke a distinct configured Verifier with immutable criteria/evidence/snapshot context and its own attribution, rather than treating current __verify provider reuse as independence.
- [ ] Verifier cannot mutate the task/workspace or approve itself; absent/unavailable evaluator returns verification_unavailable/awaiting_agent.
- [ ] Stale evidence or changed target cannot complete a task/Plan; accepted evidence atomically records the evaluator and exact verified revision/snapshot.
- [ ] Deterministic-only M1 remains functional; failed semantic attempts and known/unknown inference cost are retained without double charging.

## Verification coverage

A03, A23, A27 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

server commands verification and orchestration verification admission, agent Verifier configuration/execution, evidence and spend integration.

## Out of scope

Relying on JEV confidence as verification or giving the Verifier the task's execution grant.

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
