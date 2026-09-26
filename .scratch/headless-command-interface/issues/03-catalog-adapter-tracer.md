# [Headless H03 · M1] Discover documented commands through CLI, HTTP and agent adapters

<!-- rushdino-headless-adr0006:H03 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§4–6; appendix §§1, 7, 9. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #91 (H01): Validate an isolated ECMAScript worker and host-call bridge
- #92 (H02): Prove macOS process confinement and scoped CLI transport

## Outcome and scope

Deliver the smallest production vertical path: catalog.list/describe and redacted system.health/status through a common contract registry, HTTP routes, rushdino scope/action CLI and compact command tool via SystemBroker. Extend the existing seams directly; no speculative standalone refactor is required.

## Acceptance criteria

- [ ] All adapters return equivalent canonical versioned envelopes, stable errors and bounded data for the same authorized read; machine stdout is one JSON envelope and diagnostics use stderr.
- [ ] One semantic source generates help, schema/catalog and JEV descriptions including purpose, fitting/non-fitting examples, effects, resource selectors, preconditions, retry/recovery and completion signals.
- [ ] All 19 ADR scopes are declared with ownership/routing examples; reserved or backend-unavailable commands cannot become executable candidates.
- [ ] Missing handler/contract pairs and incompatible contract versions are rejected; catalog hashes are stable and visibility is caller-scoped.
- [ ] CLI rejects conflicting typed flags/--args-file inputs, parses files locally and never asks the server to open a caller-selected path. Implement the specified exit mapping: 0 completed success, 2 invalid invocation, 3 authority/approval refusal, 4 state/request conflict, 5 execution failure, 6 pending after bounded wait, 7 unavailable transport/backend or unknown outcome. Verify discovery/input/transport cases here and complete real execution cases in H17.

## Verification coverage

A01, A02 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/common/src/commands (new), crates/server/src/commands (new), routes, crates/agent SystemBroker/tool registry, crates/cli.

## Out of scope

Mutating commands, unrestricted legacy tool migration and implementing reserved scopes.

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

## Current gate status — PR #122

Still blocked by #92. H01 has passing feasibility evidence, but the measured H02 backend failed process-group escape and supervisor-failure cleanup. [H02 decision](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h02/decision.md). Do not treat the validation prototypes as an available production backend or advance M1 before this gate is resolved.
