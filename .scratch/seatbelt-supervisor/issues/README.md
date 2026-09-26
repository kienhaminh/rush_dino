# Seatbelt / Supervisor ticket plan

Source: [spec](../spec.md), [research](../research.md), existing epic #90 and gate #92.
[S00 / #139](https://github.com/kienhaminh/rush_dino/issues/139) is the published specification/index, not another implementation epic.

Four new bounded M0 validation tickets decompose the unresolved part of #92. Existing
production tickets retain implementation ownership; no broad preparatory refactor is
justified by the `SystemBroker` seam. The user requested ticket creation after selecting
this direction; publication does not enable production or change lifetime guarantees.

| Ticket | Deliverable | Blocked by |
| --- | --- | --- |
| [S01](01-seatbelt-resource-boundary.md) / [#140](https://github.com/kienhaminh/rush_dino/issues/140) | Effective Seatbelt policy, private channel and inherited-authority fixtures | None |
| [S02](02-native-domain-proof.md) / [#141](https://github.com/kienhaminh/rush_dino/issues/141) | Native membership and atomic control feasibility proof | None |
| [S03](03-supervisor-fault-proof.md) / [#142](https://github.com/kienhaminh/rush_dino/issues/142) | Separate Supervisor launch, owner-death and recovery probe | Positive S01, S02 |
| [S04](04-package-performance-gate.md) / [#143](https://github.com/kienhaminh/rush_dino/issues/143) | Signed package, useful workload and measured overhead | Positive S03 |
| #92 / H02 | Final native backend decision covering L01–L14 | Positive S01–S04 |
| #98 / H08 | Production helper, confined launch, durable receipts/get/wait | #95, #97, #84; explicit #92 gate |
| #99 / H09 | Production sessions and every stop trigger | #98 |
| #105 / H15 | Authenticated restart recovery and reconciliation | #99, #100 |
| #106 / H16 | Desktop cleanup/effect status and evidence | Existing #103, #105, #86, #88 |
| #107 / H17 | Full production E2E with packaged helper | Existing #102, #104, #105, #106 |

No cycle: the new M0 probes use fixture controllers and do not depend on M1 production
code. S00 is an index only, not a blocker that requires its children to be completed.
Ticket closure with NO-GO never satisfies a positive-evidence dependency. S02 stops
with an explicit blocker if no viable native primitive can be justified.

Initially only S01/S02 received `ready-for-agent`. S01 now has a
[bounded resource PASS](../validation/s01/decision.md), pending PR #152 review/merge.
S02's
[bounded capability investigation](../validation/s02/decision.md) is now NO-GO and
its readiness is removed; conditional runtime proof remains unsatisfied. New tickets do not implement Phase 1, enable
background operation (#118–#120), replace Plan/Playbook, or modify other worktrees.
Coordinate edits to shared probe entrypoints even when the investigations run in parallel.

## Verification of this plan

Before publication: inspect existing issues for overlap, review spec consistency,
validate local links and the combined DAG. After publication: fetch every new/changed
issue and compare body, dependency links, open state and labels. Retain the publication
mapping and verification artifact here. Runtime tests belong to implementation, not
this documentation-only change.
