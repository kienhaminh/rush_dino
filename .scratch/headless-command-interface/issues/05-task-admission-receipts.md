# [Headless H05 · M1] Admit scoped tasks and recover request identities across lost replies

<!-- rushdino-headless-adr0006:H05 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§6–7, 9, 11; appendix §§4–5. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #94 (H04): Bind coding Activity to an authenticated project conversation
- #81: [P1-C1] Unified spend ledger, global daily cap, and Plan pause reasons
- #83: [P1-B2] Epochs: prompt snapshots applied at boundaries
- #85: [P1-C3] Per-Project caps and token caps

## Outcome and scope

Implement shared initial task admission for the operator CLI and trusted structured broker, persisted grants/token digests, finite task ledger bindings, Epoch/catalog pins and durable invocation/admission receipts. Add /tasks and /receipts/:request_id plus pre-send CLI request journaling. Initially admit reasoning-mode tasks; auto stays unavailable.

## Acceptance criteria

- [ ] Operator initial exec.task creates exactly one existing-queue assistant run/task after ownership validation; broker first use binds its trusted existing run and never starts a duplicate chat loop.
- [ ] Task credentials only authorize their live task/resources, cannot call operator admission/legacy administration, and cannot fall back to operator credentials, including when HMAC is disabled for ordinary local use.
- [ ] A request ID is atomically journaled with payload digest before any network send and printed to stderr; response loss plus same-ID retry or receipt lookup recovers one run/task.
- [ ] Concurrent duplicate identity produces one receipt; changed command/version/payload returns request_conflict; grants, roles and run attribution cannot come from model fields.
- [ ] Atomic limit reservation, deadline and consumed budget survive restart/fallback; integrate #81 once per billable source and pin #83 descriptions while live revocation/preconditions always win.
- [ ] Extend #85's initial Plan-only project attribution to direct command tasks using the trusted conversation/project binding. Enforce global and project caps without charging parent aggregation twice; later JEV calls use the same project identity. A task cannot avoid a project cap by running as Activity without a Plan.

## Verification coverage

A01, A06, A15, A27, A28 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Current identity contract

Use the current persisted conversation `owner_id`, `source`, `kind` and assistant-run/conversation IDs plus the new project binding. Retired channel, sender, gateway-session and external-chat/thread fields are not required inputs or trusted identity sources.

## Change surface

crates/common migrations/contracts, crates/server commands admission/auth/middleware/run queue, crates/security grants, crates/cli api_client/journal, agent SystemBroker.

## Out of scope

Process launch, autonomous controller and duplicating the existing Epoch or spend ledger.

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
