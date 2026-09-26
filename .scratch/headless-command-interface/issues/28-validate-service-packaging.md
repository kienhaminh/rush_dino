# [Headless H28 · M5] Validate packaged macOS background service ownership and helper lifecycle

<!-- rushdino-headless-adr0006:H28 -->

Status: blocked
Milestone: M5
Ticket kind: validation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§13–15. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #110 (H20): Calibrate JEV policy and compare tools, scripts and automatic execution

## Outcome and scope

Run a bounded packaged-macOS prototype of the background service/helper launch, signing and authenticated desktop discovery/attachment. Record an ownership/transfer and stop/recovery design before production background mode. This optional lifecycle track may run alongside M3 after M2.

## Acceptance criteria

- [ ] A packaged prototype can continue a contained fixture after desktop disconnect, then attach the same authenticated client without a second dispatcher.
- [ ] Concurrent startup and ownership-transfer probes demonstrate one owner per runtime home/database and explicit loser behavior.
- [ ] Service termination leaves verifiable cleanup/unknown evidence, does not retain usable stale task credentials and preserves pending decision records.
- [ ] Publish reproducible OS/signing/install/start/stop/uninstall evidence and an implementation decision; unsupported packaging leaves background unavailable.

## Verification coverage

A25, A26 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

macos server launcher/helper packaging, scripts, server dispatcher ownership/startup.

## Out of scope

Default-on service, remote hosting or production lifecycle policy changes before validation.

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
