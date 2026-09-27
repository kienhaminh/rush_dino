# [Headless H17 · M1] Qualify the complete coding command path with reproducible E2E evidence

<!-- rushdino-headless-adr0006:H17 -->

Status: blocked
Milestone: M1
Ticket kind: qualification

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§14–15. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #102 (H12): Integrate a recorded diff while preserving concurrent user changes
- #104 (H14): Verify pinned coding checks against an immutable final snapshot
- #105 (H15): Recover and reconcile interrupted executions without replaying effects
- #106 (H16): Inspect nested command executions and evidence in desktop traces

## Outcome and scope

Integrate the existing per-slice E2E cases into one repeatable production-app coding fixture and review M1 readiness. Exercise CLI/HTTP/WS/tool paths, real effects, actual confinement, restart and cleanup; this aggregates tests already written before implementation rather than deferring testing until release.

## Acceptance criteria

- [ ] The M1 scenario set listed below passes against production build_app, real migrations/listeners, fixture credentials and disposable RUSHDINO_HOME.
- [ ] The script produces the expected diff, pinned verification receipt and visible failed-attempt history; authorization/recovery fixtures independently verify unchanged protected data.
- [ ] Evidence survives temp-home cleanup and includes manifest, fixture/environment/backend versions, request/event JSONL, receipts, diff/digests, cleanup observations, SHA-256 and a replay command.
- [ ] All production Rust gates and relevant Swift/packaged smoke checks pass; readiness identifies unsupported modes instead of enabling fallbacks.
- [ ] End-to-end CLI fixtures check conflicting argument sources and every specified exit status: 0 success, 2 invalid input, 3 refusal, 4 conflict, 5 execution failure, 6 pending, 7 unavailable/unknown. Each preserves its typed JSON outcome with one stdout envelope and stderr-only diagnostics; pending or unknown work is never reported as completed success.

## Verification coverage

A01, A02, A03, A04, A05, A06, A07, A08, A09, A10, A11, A12, A13, A14, A15, A21, A27, A28, A29 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server/tests/it, tests/support, CLI E2E harness, scripts evidence runner, macos smoke fixtures.

## Out of scope

Live JEV benefit claims or new unit tests after feature implementation.

## Merged-dev implementation baseline

Revalidated against `abaa491604c7e2341308c88e649a24f9e42d507f` (PR #89). The source links above preserve the accepted design snapshot; apply these current-code facts when implementing it:

- Migrations use UTC timestamp filenames after `20260925172557_baseline.sql`; pre-baseline databases are backed up and rebuilt by `db::open_and_migrate`, not converted in place.
- Plan persistence uses `works`, `work_*`, and `workflow_*`; the service/API modules are `plan_service.rs` and `plans_api.rs`.
- Existing Plan tool reads include `nodes`, `node_attempts`, and cursor-based `events`. Reuse them while enforcing task grants independently of the desktop operator's broader view.
- Project conversation binding, PM authority, Playbook constraints, general spans, Epoch snapshots, command runtime and JEV Choice execution remain prerequisites, not delivered by this merge.

## Implementation and evidence rules

- Read repository AGENTS.md and the linked contracts before editing. Use the user-selected feature worktree/branch and integrate current dev carefully; verify the Plan/ADR baseline and prerequisite changes have landed rather than copying stale branch code.
- Write the scenario and expected failures before production changes. Prefer E2E through production build_app, real migrations/listeners, fixture credentials and a temporary RUSHDINO_HOME. Do not mock authorization, filesystem effects or the process supervisor; recorded external-provider responses are allowed at HTTP boundaries.
- Keep each PR to this vertical slice. Name new migrations `<UTC YYYYMMDDHHMMSS>_description.sql` (the current `sqlx migrate add` format), one semantic change per file; never edit merged migrations. Extend the supported baseline schema and existing `works`/`work_*`/`workflow_*` Plan tables. Preserve concurrent edits; coordinate shared registration, startup and macOS model files with prerequisite owners.
- Retain evidence outside cleaned temporary homes: environment/commit/backend/model/catalog manifest, redacted events/receipts, relevant before/after digests and diff, check/cleanup output, SHA-256 checksums and one replay instruction.
- For production changes run cargo check --workspace, cargo clippy --workspace -- -D warnings, cargo test --workspace and format touched crates only. Run swift test and packaged smoke when desktop/helper packaging changes. Validation/planning-only tickets report their applicable checks and limits instead of claiming an implementation gate.

<!-- rushdino-seatbelt-supervisor:addendum -->

## Seatbelt / Supervisor release qualification — 2026-09-26

Follow #139. M0 #140–#143 provides feasibility evidence; it does not replace production E2E here. Aggregate tests written with #98/#99/#105/#106 through real admission, CLI/structured adapters, SQLite and packaged helper.

- [ ] All L01–L14 pass on the claimed host/signing matrix, including membership before first effect, overlapping protected roots, stale identities, controller/Supervisor/actual-owner SIGKILL separately and together, and no false cancellation.
- [ ] Test crash boundaries around launch intent/spawn/receipt plus output flood, journal failure and sleep/resume. No authorization/effect/ownership mocks or outer-rescue-as-pass.
- [ ] Replay useful offline edit/build/check; record direct/Seatbelt/Supervisor performance and any approved target revisions from #143 without widening grants or cleanup bounds.
- [ ] Keep unsupported/HARNESS_LIMITED modes unavailable; produce source/binary/package/policy hashes, timelines, effects, cleanup evidence and replay instructions.
- [ ] Rust workspace gates and applicable Swift/packaged checks pass. No JEV/background rollout is implied by this gate.
