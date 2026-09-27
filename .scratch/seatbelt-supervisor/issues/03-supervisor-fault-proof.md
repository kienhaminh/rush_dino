# [Headless S03 · M0] Validate separate Supervisor launch and failure recovery

<!-- rushdino-seatbelt-supervisor:S03 -->

GitHub: [#142](https://github.com/kienhaminh/rush_dino/issues/142). Specification: [#139](https://github.com/kienhaminh/rush_dino/issues/139).

Status: blocked.
Kind: validation. Parent gate: #92; headless epic: #90.
Source: [Supervisor spec](../spec.md), §§3, 5–8, 10; lifetime L03–L05/L08–L12.

## Blocked by

- #140 / S01 — positive resource-boundary evidence.
- #141 / S02 — positive native membership/control proof with a viable owner-failure mechanism.

Validation update (2026-09-26, PR #152): S01 has a
[bounded resource PASS](../validation/s01/decision.md), pending review/merge. S02's
[capability investigation](../validation/s02/decision.md) is NO-GO for the assessed
candidates; its runtime proof remains unsatisfied. This ticket is still blocked and
no S03 prototype or fault qualification has been started.

## Outcome and scope

Build a bounded separate-Supervisor prototype using the qualified pair, a fixture
controller and two independently stoppable executions. Validate its private protocol,
durable launch handshake, controller-loss behavior and actual lifetime-owner failure.
Use the existing scenario harness; production ledger/API/session integration stays in
#98/#99/#105. Do not invent a full second command runtime for this probe.

## Acceptance criteria

- [ ] Inventory failure scenarios and declare timing limits before running faults;
  measure against the spec's 2s heartbeat / 6s detection / 2s grace / 3s confirmation
  targets and 5s post-bound observation. Any revised target is explicitly justified.
- [ ] Same request/payload cannot launch twice under concurrent retry and lost replies;
  conflicting payload is rejected. Fault before/after intent, domain establishment,
  spawn and receipt; persist unknown when evidence cannot determine launch/effects.
- [ ] Kill server/controller, Supervisor and every actual lower-level lifetime owner
  separately, then in combination. Complete domain shutdown stays within its declared
  bound independently of cooperative cleanup; an extra watchdog alone is not proof.
- [ ] Cancel, expiry, revocation, parent abort and kill-switch fixture events fence
  new admissions/input and use the same stop path. Polling never extends a deadline.
- [ ] Closed inherited channels, full output pipes, oversized/malformed IPC and a
  stalled consumer cannot block stop. Stale/cross-task control and task-mode attempts
  to administer the Supervisor are rejected.
- [ ] Disk-full/corrupt journal and helper setup failure cannot cause unrestricted
  launch or false terminal success. On uncertain cleanup, retain holds and deny continuation.
- [ ] Recovery authenticates generations, never relaunches a pending intent, never
  revives a stopping execution, and preserves effects/cleanup as separate facts.
- [ ] Record sleep/resume, deadline clock-change and stale-boot behavior; two task
  domains and an unrelated sentinel retain precise cancellation boundaries.
- [ ] Every case saves externally observed effects, domain/process evidence and outer
  rescue separately; no self-expiry or rescue can masquerade as candidate success.

## Verification and completion

Store probe/evidence under `scripts/headless-lifetime/` and
`.scratch/seatbelt-supervisor/validation/s03/`. Keep this a bounded native process E2E,
not mocked supervision. S04 requires positive S03 evidence; NO-GO/HARNESS_LIMITED keeps
#92 and production blocked. Excludes M5 background continuation, new agent commands,
operator-runtime access and Phase 1 implementation.
