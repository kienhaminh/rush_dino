# [Headless H13 · M1] Compose file and process commands in a fresh bounded script worker

<!-- rushdino-headless-adr0006:H13 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§4, 8–10; appendix §4. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #96 (H06): Read and edit project files with grants and optimistic digests
- #97 (H07): Store and retrieve immutable bounded execution artifacts
- #99 (H09): Interact with process sessions and stop every owned descendant
- #100 (H10): Resolve durable command approvals from the desktop

## Outcome and scope

Integrate the M0 worker for exec.script with immutable source/input artifacts and rd.call/rd.emit. Host calls use ordinary task admission, shared grants/limits and supervisor-assigned child receipt identities; return selected output plus mandatory outcomes.

## Acceptance criteria

- [ ] One script can find/read/edit a disposable fixture, launch checks, inspect failures and emit a bounded summary without a reasoning turn per child call.
- [ ] Every invocation has fresh JS state; no ambient IO/provider credentials exist, and recursive exec.script/exec.task is rejected in v1.
- [ ] Caught failed children remain visible with evidence; partial prior effects survive later failure and a script replay never silently repeats unknown effects.
- [ ] CPU/memory/source/output bounds and worker crashes do not crash Axum; pending promises settle or time out under the parent deadline.
- [ ] Session handles remain owned after script return; script completion is distinct from verified task success.

## Verification coverage

A03, A09, A10, A11 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server commands script worker/host bridge, common envelopes, artifacts, CLI/tool integration, macos helper packaging.

## Out of scope

Persistent heaps, JEV-generated code or marking tasks succeeded from a script return value.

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
