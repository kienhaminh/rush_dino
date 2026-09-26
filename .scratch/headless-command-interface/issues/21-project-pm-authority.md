# [Headless H21 · M3] Route project work through a persisted PM authority boundary

<!-- rushdino-headless-adr0006:H21 -->

Status: blocked
Milestone: M3
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§3, 7, 12; ADR 0001. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #110 (H20): Calibrate JEV policy and compare tools, scripts and automatic execution
- #94 (H04): Bind coding Activity to an authenticated project conversation
- #100 (H10): Resolve durable command approvals from the desktop

## Outcome and scope

Extend the minimal M1 association to Main/project PM routing, default PM definition with project overrides, trusted delegation attribution and project-scoped summaries. Main routes and allocates; direct PM Activity remains possible without a Plan.

## Acceptance criteria

- [ ] A request from Main enters the selected project's PM conversation with source attribution; direct project messages remain there and report a summary to Main.
- [ ] PM/delegated roles come from persisted trusted context; agent text, project IDs and candidate descriptions cannot mint PM authority.
- [ ] Cross-project Plan mutation and arbitrary delegated plan calls remain denied; legal PM requests can reach domain admission.
- [ ] Project folders, histories and granted budgets remain scoped across routing/restart; routing does not reset task usage or transfer operator authority.
- [ ] Main routing uses authenticated conversation identity and the supported desktop conversation; it does not assume a seeded `main` conversation or revive retired channel/thread identities. Desktop-source task calls cannot inherit operator-wide cross-project Plan access.

## Verification coverage

A22 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/agent conversations/delegation/SystemBroker, server project/PM admission and routes, common models/migrations, macos project Activity.

## Out of scope

One PM agent definition per project, mandatory Plan creation or shell-capable Plan nodes.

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
