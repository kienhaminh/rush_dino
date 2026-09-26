<!-- rushdino-headless-adr0006:epic -->
## Objective

Implement the accepted headless command interface for RushDino: one documented CLI/structured contract, agent-composed scripts, and bounded JEV next-step selection. Delivery priority is coding execution → Plan/Playbook → selectively approved scope expansion. Background service is a separate opt-in lifecycle track. The desktop remains the operator surface.

## Accepted source

- [ADR 0006 — accepted](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md)
- [Implementation specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md)
- [Command contracts and scopes](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md)

These links pin the approved documents at b20acd0. Implementation branches target current dev after prerequisite changes land; do not build against a stale source snapshot.

## Merged-dev implementation baseline

Revalidated against `abaa491604c7e2341308c88e649a24f9e42d507f` (PR #89). The source links above preserve the accepted design snapshot; apply these current-code facts when implementing it:

- Migrations use UTC timestamp filenames after `20260925172557_baseline.sql`; pre-baseline databases are backed up and rebuilt by `db::open_and_migrate`, not converted in place.
- Plan persistence uses `works`, `work_*`, and `workflow_*`; the service/API modules are `plan_service.rs` and `plans_api.rs`.
- Existing Plan tool reads include `nodes`, `node_attempts`, and cursor-based `events`. Reuse them while enforcing task grants independently of the desktop operator's broader view.
- Project conversation binding, PM authority, Playbook constraints, general spans, Epoch snapshots, command runtime and JEV Choice execution remain prerequisites, not delivered by this merge.

## Delivery gates

| Phase | Tickets | Outcome / gate |
| --- | --- | --- |
| M0 | H01–H02 | Prove the JS worker, actual macOS confinement, private CLI channel and descendant cleanup; fail closed if requirements cannot be met. |
| M1 | H03–H17 | End-to-end coding commands/scripts, authority, evidence, approvals, verification and recovery. A01–A15, A21, A27–A29 pass with repeatable artifacts. |
| M2 | H18–H20 | Observe first, then bounded JEV control; held-out C0/C1/C2 evaluation gates automatic rollout. A16–A20. |
| M3 | H21–H26 | Trusted PM, constrained Playbooks, Plan patch/lifecycle commands and independent semantic Verifier. A22–A24 plus stale-evidence checks. |
| M4 | H27 | Select/specify the next reserved scope; this is a planning gate, not permission to implement every integration. |
| M5 | H28–H30 | Validate packaging, ensure one runtime owner, then desktop opt-in and recovery. A25–A26; may proceed alongside M3 after M2. |

M0 validation is the only initial ready work. Production rollout of partial M1 implementations stays gated until H17; auto execution stays gated by H20. Mark a downstream issue ready only when each blocking capability is integrated and verified, not merely because its issue has been closed.

## Existing prerequisites

Reuse #81 (unified ledger), #83 (Epoch snapshots), #84 (kill switch), #85 (Project caps), #86 (desktop trace panel), and #88 (Epoch/control/cost spans), including their own blockers #79/#80/#82. Do not recreate or close #78 or its children as part of this epic.

## Execution rules

- Every child is a bounded vertical slice or explicitly marked validation/qualification/planning gate, with its own binary acceptance checklist and external verification seam.
- No generic prefactoring blocker is needed: SystemBroker, CLI/API adapters and existing Plan handlers provide the seams. Extract only what the behavior slice needs.
- Plan revision migration follows expand in H24, migrate consumers and contract only unused paths in H25.
- Write E2E scenarios before production code; real admission, effects and confinement use a disposable RUSHDINO_HOME. Save manifest, hashes, receipts/events, diffs, check output, cleanup evidence and replay instructions outside deleted temp homes.
- Preserve all 19 scope boundaries, resource grants and operator-only publication/approval. Neither a candidate description nor JEV can confer authority.
- Each ticket declares Blocked by links. Only H01/H02 receive ready-for-agent initially.

## Child tickets

- [ ] #91 — **H01 / M0**: Validate an isolated ECMAScript worker and host-call bridge
- [ ] #92 — **H02 / M0**: Prove macOS process confinement and scoped CLI transport
- [ ] #93 — **H03 / M1**: Discover documented commands through CLI, HTTP and agent adapters
- [ ] #94 — **H04 / M1**: Bind coding Activity to an authenticated project conversation
- [ ] #95 — **H05 / M1**: Admit scoped tasks and recover request identities across lost replies
- [ ] #96 — **H06 / M1**: Read and edit project files with grants and optimistic digests
- [ ] #97 — **H07 / M1**: Store and retrieve immutable bounded execution artifacts
- [ ] #98 — **H08 / M1**: Launch contained processes with durable handles and receipts
- [ ] #99 — **H09 / M1**: Interact with process sessions and stop every owned descendant
- [ ] #100 — **H10 / M1**: Resolve durable command approvals from the desktop
- [ ] #101 — **H11 / M1**: Inspect and isolate a dirty coding workspace without losing edits
- [ ] #102 — **H12 / M1**: Integrate a recorded diff while preserving concurrent user changes
- [ ] #103 — **H13 / M1**: Compose file and process commands in a fresh bounded script worker
- [ ] #104 — **H14 / M1**: Verify pinned coding checks against an immutable final snapshot
- [ ] #105 — **H15 / M1**: Recover and reconcile interrupted executions without replaying effects
- [ ] #106 — **H16 / M1**: Inspect nested command executions and evidence in desktop traces
- [ ] #107 — **H17 / M1**: Qualify the complete coding command path with reproducible E2E evidence
- [ ] #108 — **H18 / M2**: Observe typed JEV choices over documented immutable candidates
- [ ] #109 — **H19 / M2**: Run a bounded JEV next-step loop with reasoning fallback and resume
- [ ] #110 — **H20 / M2**: Calibrate JEV policy and compare tools, scripts and automatic execution
- [ ] #111 — **H21 / M3**: Route project work through a persisted PM authority boundary
- [ ] #112 — **H22 / M3**: Draft and diff constrained Playbooks through commands and desktop
- [ ] #113 — **H23 / M3**: Publish reviewed Playbooks and pin exact versions to projects
- [ ] #114 — **H24 / M3**: Create and patch Plans with shared Stage and Gate enforcement
- [ ] #115 — **H25 / M3**: Use shared Plan commands for lifecycle and migrate revision callers
- [ ] #116 — **H26 / M3**: Verify semantic completion with a separately attributed Verifier
- [ ] #117 — **H27 / M4**: Qualify the next reserved scope before enabling new commands
- [ ] #118 — **H28 / M5**: Validate packaged macOS background service ownership and helper lifecycle
- [ ] #119 — **H29 / M5**: Enforce one runtime owner across desktop and background service
- [ ] #120 — **H30 / M5**: Opt into background work and recover it from the desktop

## Dependency index

| Ticket | Blocked by |
| --- | --- |
| #91 | Feasibility passed; pending PR review |
| #92 | M0 candidate NO-GO; lifetime boundary unresolved |
| #93 | #91, #92 |
| #94 | #93 |
| #95 | #94, #81, #83, #85 |
| #96 | #95 |
| #97 | #95 |
| #98 | #95, #97, #84 |
| #99 | #98 |
| #100 | #95, #99 |
| #101 | #96, #97 |
| #102 | #101, #100 |
| #103 | #96, #97, #99, #100 |
| #104 | #101, #103, #100 |
| #105 | #99, #100 |
| #106 | #103, #105, #86, #88 |
| #107 | #102, #104, #105, #106 |
| #108 | #107 |
| #109 | #108 |
| #110 | #109, #85 |
| #111 | #110, #94, #100 |
| #112 | #111 |
| #113 | #112, #100 |
| #114 | #113 |
| #115 | #114 |
| #116 | #115, #104 |
| #117 | #116 |
| #118 | #110 |
| #119 | #118, #105, #84 |
| #120 | #119, #106, #100 |

## E2E coverage index

- **A01**: #93, #95, #96, #98, #107, #115
- **A02**: #93, #107, #117
- **A03**: #103, #104, #107, #116
- **A04**: #96, #107
- **A05**: #92, #98, #107
- **A06**: #95, #96, #98, #102, #107
- **A07**: #99, #107
- **A08**: #92, #99, #100, #107, #119
- **A09**: #91, #103, #106, #107
- **A10**: #91, #97, #99, #103, #107
- **A11**: #96, #102, #103, #107
- **A12**: #101, #102, #107
- **A13**: #100, #107, #120
- **A14**: #100, #107, #113
- **A15**: #95, #98, #105, #107
- **A16**: #108, #109, #110
- **A17**: #108, #109, #110
- **A18**: #108, #109, #110
- **A19**: #109, #110
- **A20**: #109, #110
- **A21**: #97, #106, #107
- **A22**: #111, #114, #115
- **A23**: #114, #115, #116
- **A24**: #112, #113
- **A25**: #118, #120
- **A26**: #118, #119, #120
- **A27**: #94, #95, #104, #107, #116
- **A28**: #95, #107
- **A29**: #105, #107, #120

## Implementation progress — M0 validation

Work is isolated on `feat/headless-command-interface`, draft [PR #122](https://github.com/kienhaminh/rush_dino/pull/122), based on dev `cff44b3`.

- #91: QuickJS feasibility validated with **30 passing process cases**, including real fixture edits/checks, resource exhaustion, asynchronous response ordering, supervisor cancellation/setup cleanup and concurrent Axum health requests. [Decision and replay evidence](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h01/decision.md).
- #92: **NO-GO for the measured Seatbelt/process-group candidate.** A `setsid()` descendant kept mutating the fixture after the original group was signalled and after supervisor SIGKILL. Filesystem/credential/network/channel/build/package fixtures passed, but the lifetime boundary did not. [Measured decision](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h02/decision.md).
- #93–#120 remain blocked by M0/task dependencies. No production command runtime, JEV controller or background mode is enabled.
- The user explicitly chose to leave Phase 1 #79–#88 outside this branch. Their required dependencies stay open until they merge.

No target issue is closed by this draft. The H02 result rejects this candidate, not every possible macOS backend; validate a lifetime/ownership boundary that survives group escape and supervisor failure before M1.

<!-- rushdino-seatbelt-supervisor:addendum -->

## Seatbelt and separate Supervisor — 2026-09-26

Architecture selected by the user: Seatbelt resource confinement plus a separate Supervisor. [Full specification, primary-source research and L01–L14 acceptance](https://github.com/kienhaminh/rush_dino/issues/139).

- #140 / S01: qualify the resource policy, inherited authority and protected exclusions.
- #141 / S02: prove native membership before first effect and identity-safe control, or record a bounded NO-GO.
- #142 / S03: validate launch journaling, independent owner failure and recovery; requires positive #140/#141.
- #143 / S04: qualify packaged behavior and measure overhead; requires positive #142.

#92 consumes positive evidence from all four. The new probes do not depend on M1, so no cycle is introduced. A closed NO-GO ticket never satisfies a dependency. Production stays in #98/#99/#105/#106/#107; no issue is closed by this planning update. A VM or weaker cleanup contract is not selected.

Dependency freshness: #81/#83 are now closed, with spend-ledger/Epoch migrations on local dev 6721079; the feature worktree must still integrate and verify those hooks. #84/#85/#86/#88 remain open. Historical baseline notes above describe their dated snapshots; they do not override this status. Phase 1 implementation remains outside this branch.
