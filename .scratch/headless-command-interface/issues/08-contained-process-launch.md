# [Headless H08 · M1] Launch contained processes with durable handles and receipts

<!-- rushdino-headless-adr0006:H08 -->

Status: blocked
Milestone: M1
Ticket kind: vertical implementation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§6–7, 9, 11; appendix §4. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #92 (H02): positive native Seatbelt/Supervisor qualification
- #95 (H05): Admit scoped tasks and recover request identities across lost replies
- #97 (H07): Store and retrieve immutable bounded execution artifacts
- #84: [P1-C2] Kill switch and auto-pause of failing cron jobs and Agents

## Outcome and scope

Productionize the validated backend for exec.process oneshot argv execution. Persist intent before spawn, supervisor/process identity and output provenance, return an execution handle immediately, and expose execution.get/wait. Connect admission to existing kill-switch policy.

## Acceptance criteria

- [ ] A real fixture build executes exact argv, permitted cwd/environment and limits through either adapter; launch failure and process exit/signal are separate from transport outcome.
- [ ] Concurrent same-ID launch, CLI disconnect and lost server reply never launch a second process; uncertain effects remain unknown.
- [ ] Confinement reaches children/grandchildren and private task-mode CLI invocations; missing backend is explicit sandbox_unavailable.
- [ ] get/wait enforce ownership and bounded waits with monotonic output cursors; wait timeout does not kill the process or extend its deadline.
- [ ] New launch respects #84; command-enabled tasks cannot reach an unrestricted legacy shell/coding-agent path.

## Verification coverage

A01, A05, A06, A15 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server commands supervisor/process/receipts, crates/security backend, CLI, agent SystemBroker, #84 admission hook.

## Out of scope

Interactive stdin sessions, PTYs or transparent survival across server restart.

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

## Seatbelt / separate Supervisor implementation contract — 2026-09-26

Follow #139; #92 must have positive #140–#143 evidence before production work. This issue owns the production Rust Supervisor executable, server client injection through SystemBroker, policy compiler/launcher, packaging and launch/get/wait behavior as one vertical slice. Reuse the validated primitive; do not substitute process groups or PID scans.

- [ ] Start one Supervisor per command task and create independently cancellable domains per exec.process; the task's script worker is also owned. Verify helper identity and protocol; do not locate trusted helpers through workload PATH.
- [ ] Enforce effective Seatbelt policy, inherited-FD/environment allowlists and protected exclusions, including roots overlapping synthetic runtime state. Bind policy/grant/protocol digests to receipts.
- [ ] Keep task-mode CLI and Supervisor control channels separate; cross-task/stale generations cannot administer domains or gain operator authority.
- [ ] Persist server intent and Supervisor prepare/launch observations around spawn; idempotency and crashes at every boundary produce one launch or explicit uncertainty, never automatic replay.
- [ ] Extend existing execution records with domain/boot identities, deadlines, output cursors and cleanup evidence; keep one server DB writer and a bounded protected Supervisor journal. Journal failure cannot produce unrestricted launch or false success.
- [ ] Root exit does not settle success while descendants remain. Bounded output cannot starve stop. Command-enabled tasks cannot reach legacy unrestricted shell/coding-agent paths.

Sessions/all stop triggers remain #99; recovery/reconciliation #105; desktop #106; full qualification #107. Use the user's selected worktree/branch and integrate current dev prerequisites carefully rather than creating an independent parallel implementation.
