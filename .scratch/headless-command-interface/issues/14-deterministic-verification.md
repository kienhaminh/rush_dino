# [Headless H14 · M1] Verify pinned coding checks against an immutable final snapshot

<!-- rushdino-headless-adr0006:H14 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §8 verification, §§9, 11; appendix §§4–5. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #101 (H11): Inspect and isolate a dirty coding workspace without losing edits
- #103 (H13): Compose file and process commands in a fresh bounded script worker
- #100 (H10): Resolve durable command approvals from the desktop

## Outcome and scope

Implement protected immutable admission checks and execution.verify. Freeze ordinary admissions, settle active processes, snapshot the workspace and run deterministic checks with read-only source and explicitly granted output paths.

## Acceptance criteria

- [ ] Each check result binds criterion/check ID, command/args digest, evaluator, criteria version, invocation/artifacts and exact snapshot digest.
- [ ] Only complete passing checks plus unchanged target atomically transition verifying to succeeded; no caller/JEV verdict is accepted.
- [ ] Earlier/unrelated successful processes, changed check definitions and edits after checking cannot satisfy completion.
- [ ] Failed/incomplete/stale checks return awaiting_agent with evidence and unchanged consumed budget; expired limits stop work.
- [ ] Natural-language criteria return verification_unavailable until the independent Verifier ticket is delivered; successful deterministic fixtures include a replayable receipt.

## Verification coverage

A03, A27 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server commands verification/lifecycle, immutable artifacts, contained supervisor, task admission check schemas.

## Out of scope

Using current __verify/provider reuse as proof of independent semantic assessment.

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
