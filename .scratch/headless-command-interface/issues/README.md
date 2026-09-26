# Headless command interface — ticket plan

Source: [spec](../spec.md), [contracts](../command-contracts.md), accepted ADR 0006 at b20acd0.

Published: [epic #90](https://github.com/kienhaminh/rush_dino/issues/90), 30 tickets #91–#120.

30 bounded tickets. H01 feasibility passed; H02 produced a measured candidate NO-GO.
H03–H30 remain blocked. See [implementation progress](../implementation-progress.md).
Existing Phase 1 tickets #79–#88 remain their source of truth. Revalidated against merged dev `abaa491`; no implementation ticket is complete merely because the baseline merged. See the post-merge review in the parent directory.

2026-09-26 addendum: native Seatbelt plus a separate Supervisor is selected. See the
[four-ticket M0 follow-up](../../seatbelt-supervisor/issues/README.md); #92 now consumes
their positive evidence. #98/#99/#105/#106/#107 remain production owners. #81/#83 are
closed on GitHub and present on later local dev, but the feature worktree still needs
integration/verification; #84/#85/#86/#88 remain open. No downstream gate is opened.

No preparatory refactor blocker is justified: SystemBroker, existing Plan domain handlers and CLI/API seams already provide the integration points. Local extractions belong to the relevant behavior slice.
Plan revision changes use expand (H24), caller migration and conditional contract (H25).
M4 H27 is a planning gate; reserved scopes are not implicitly authorized for implementation.
M5 can proceed after M2 alongside M3 because its concrete prerequisites are lifecycle and recovery, not Playbook authoring.

| Ticket | Phase | Deliverable | Blocked by |
| --- | --- | --- | --- |
| [H01](01-validate-js-worker.md) · [#91](https://github.com/kienhaminh/rush_dino/issues/91) | M0 | Validate an isolated ECMAScript worker and host-call bridge | None |
| [H02](02-validate-macos-confinement.md) · [#92](https://github.com/kienhaminh/rush_dino/issues/92) | M0 | Prove macOS process confinement and scoped CLI transport | #140–#143 positive evidence |
| [H03](03-catalog-adapter-tracer.md) · [#93](https://github.com/kienhaminh/rush_dino/issues/93) | M1 | Discover documented commands through CLI, HTTP and agent adapters | H01, H02 |
| [H04](04-project-conversation-binding.md) · [#94](https://github.com/kienhaminh/rush_dino/issues/94) | M1 | Bind coding Activity to an authenticated project conversation | H03 |
| [H05](05-task-admission-receipts.md) · [#95](https://github.com/kienhaminh/rush_dino/issues/95) | M1 | Admit scoped tasks and recover request identities across lost replies | H04, #81, #83, #85 |
| [H06](06-scoped-file-commands.md) · [#96](https://github.com/kienhaminh/rush_dino/issues/96) | M1 | Read and edit project files with grants and optimistic digests | H05 |
| [H07](07-scoped-artifact-evidence.md) · [#97](https://github.com/kienhaminh/rush_dino/issues/97) | M1 | Store and retrieve immutable bounded execution artifacts | H05 |
| [H08](08-contained-process-launch.md) · [#98](https://github.com/kienhaminh/rush_dino/issues/98) | M1 | Launch contained processes with durable handles and receipts | H05, H07, #84 |
| [H09](09-sessions-cancellation.md) · [#99](https://github.com/kienhaminh/rush_dino/issues/99) | M1 | Interact with process sessions and stop every owned descendant | H08 |
| [H10](10-durable-approvals.md) · [#100](https://github.com/kienhaminh/rush_dino/issues/100) | M1 | Resolve durable command approvals from the desktop | H05, H09 |
| [H11](11-workspace-snapshots.md) · [#101](https://github.com/kienhaminh/rush_dino/issues/101) | M1 | Inspect and isolate a dirty coding workspace without losing edits | H06, H07 |
| [H12](12-workspace-integration.md) · [#102](https://github.com/kienhaminh/rush_dino/issues/102) | M1 | Integrate a recorded diff while preserving concurrent user changes | H11, H10 |
| [H13](13-composed-scripts.md) · [#103](https://github.com/kienhaminh/rush_dino/issues/103) | M1 | Compose file and process commands in a fresh bounded script worker | H06, H07, H09, H10 |
| [H14](14-deterministic-verification.md) · [#104](https://github.com/kienhaminh/rush_dino/issues/104) | M1 | Verify pinned coding checks against an immutable final snapshot | H11, H13, H10 |
| [H15](15-reconcile-unknown-execution.md) · [#105](https://github.com/kienhaminh/rush_dino/issues/105) | M1 | Recover and reconcile interrupted executions without replaying effects | H09, H10 |
| [H16](16-desktop-command-traces.md) · [#106](https://github.com/kienhaminh/rush_dino/issues/106) | M1 | Inspect nested command executions and evidence in desktop traces | H13, H15, #86, #88 |
| [H17](17-coding-release-gate.md) · [#107](https://github.com/kienhaminh/rush_dino/issues/107) | M1 | Qualify the complete coding command path with reproducible E2E evidence | H12, H14, H15, H16 |
| [H18](18-jev-observe-choice.md) · [#108](https://github.com/kienhaminh/rush_dino/issues/108) | M2 | Observe typed JEV choices over documented immutable candidates | H17 |
| [H19](19-bounded-jev-controller.md) · [#109](https://github.com/kienhaminh/rush_dino/issues/109) | M2 | Run a bounded JEV next-step loop with reasoning fallback and resume | H18 |
| [H20](20-jev-calibration-rollout.md) · [#110](https://github.com/kienhaminh/rush_dino/issues/110) | M2 | Calibrate JEV policy and compare tools, scripts and automatic execution | H19, #85 |
| [H21](21-project-pm-authority.md) · [#111](https://github.com/kienhaminh/rush_dino/issues/111) | M3 | Route project work through a persisted PM authority boundary | H20, H04, H10 |
| [H22](22-playbook-drafts.md) · [#112](https://github.com/kienhaminh/rush_dino/issues/112) | M3 | Draft and diff constrained Playbooks through commands and desktop | H21 |
| [H23](23-publish-pin-playbooks.md) · [#113](https://github.com/kienhaminh/rush_dino/issues/113) | M3 | Publish reviewed Playbooks and pin exact versions to projects | H22, H10 |
| [H24](24-plan-patch-invariants.md) · [#114](https://github.com/kienhaminh/rush_dino/issues/114) | M3 | Create and patch Plans with shared Stage and Gate enforcement | H23 |
| [H25](25-plan-lifecycle-migration.md) · [#115](https://github.com/kienhaminh/rush_dino/issues/115) | M3 | Use shared Plan commands for lifecycle and migrate revision callers | H24 |
| [H26](26-independent-verifier.md) · [#116](https://github.com/kienhaminh/rush_dino/issues/116) | M3 | Verify semantic completion with a separately attributed Verifier | H25, H14 |
| [H27](27-scope-expansion-intake.md) · [#117](https://github.com/kienhaminh/rush_dino/issues/117) | M4 | Qualify the next reserved scope before enabling new commands | H26 |
| [H28](28-validate-service-packaging.md) · [#118](https://github.com/kienhaminh/rush_dino/issues/118) | M5 | Validate packaged macOS background service ownership and helper lifecycle | H20 |
| [H29](29-single-runtime-owner.md) · [#119](https://github.com/kienhaminh/rush_dino/issues/119) | M5 | Enforce one runtime owner across desktop and background service | H28, H15, #84 |
| [H30](30-background-desktop-release.md) · [#120](https://github.com/kienhaminh/rush_dino/issues/120) | M5 | Opt into background work and recover it from the desktop | H29, H16, H10 |

## Scenario coverage

- A01: H03, H05, H06, H08, H17, H25
- A02: H03, H17, H27
- A03: H13, H14, H17, H26
- A04: H06, H17
- A05: H02, H08, H17
- A06: H05, H06, H08, H12, H17
- A07: H09, H17
- A08: H02, H09, H10, H17, H29
- A09: H01, H13, H16, H17
- A10: H01, H07, H09, H13, H17
- A11: H06, H12, H13, H17
- A12: H11, H12, H17
- A13: H10, H17, H30
- A14: H10, H17, H23
- A15: H05, H08, H15, H17
- A16: H18, H19, H20
- A17: H18, H19, H20
- A18: H18, H19, H20
- A19: H19, H20
- A20: H19, H20
- A21: H07, H16, H17
- A22: H21, H24, H25
- A23: H24, H25, H26
- A24: H22, H23
- A25: H28, H30
- A26: H28, H29, H30
- A27: H04, H05, H14, H17, H26
- A28: H05, H17
- A29: H15, H17, H30
