# [Headless H27 · M4] Qualify the next reserved scope before enabling new commands

<!-- rushdino-headless-adr0006:H27 -->

Status: blocked
Milestone: M4
Ticket kind: planning gate

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§5, 12, 16; appendix §9; ADR 0006 scope table. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #116 (H26): Verify semantic completion with a separately attributed Verifier

## Outcome and scope

Produce the next bounded scope proposal using the accepted 19-scope map. Inventory agent/conversation/memory/web/browser/media/cron/skill candidates against existing handlers and actual demand, then specify individual vertical tickets only for the chosen next workload. This is an explicit follow-up planning gate, not authorization to implement all reserved integrations.

## Acceptance criteria

- [ ] Every reserved scope has an owning domain, fitting/non-fitting examples, resource/permission axes and a concrete existing-or-missing handler inventory.
- [ ] Proposed commands include closed schemas, effects, lifetime/delegation rules, receipts/recovery, output bounds and a scope-specific E2E fixture.
- [ ] Select and justify one next workload with bounded implementation slices/dependencies and required operator decisions; unresolved product choice stays a documented gate.
- [ ] Reserved entries remain unavailable and are absent from executable JEV shortlists until their own implementation/E2E gate passes.

## Verification coverage

A02 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

docs/adr/0006 scope ownership, command catalog descriptions, .scratch/headless-command-interface expansion follow-up.

## Out of scope

Browser/device implementation, all-scope rollout or silently extending a delegated/scheduled task's authority.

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
