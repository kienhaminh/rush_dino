# [Headless S02 · M0] Prove native process membership and identity-safe stop

<!-- rushdino-seatbelt-supervisor:S02 -->

GitHub: [#141](https://github.com/kienhaminh/rush_dino/issues/141). Specification: [#139](https://github.com/kienhaminh/rush_dino/issues/139).

Status: investigation complete with NO-GO; positive proof blocked (not ready-for-agent).
Kind: feasibility gate. Parent gate: #92; headless epic: #90.
Source: [Supervisor spec](../spec.md), §§3, 5–7, 10–11; [research R2–R5](../research.md).

## Blocked by

None. Does not depend on #92 passing or any M1 production ticket.

## Outcome and scope

Identify and justify a native, unprivileged macOS lifetime primitive before building
another candidate. It must establish complete execution membership before effects,
provide control safe against identity reuse, and have a credible owner-failure path.
Then implement the smallest falsifiable probe for its membership/control claims.
Current process groups and launchd/group-filter candidates are already NO-GO.

## Acceptance criteria

- [x] Produce a primary-source capability matrix for membership, fork/exec inheritance,
  session/group changes, atomic identity/control, owner death, APIs and distribution.
  Treat absent documentation as unknown; name the actual enforcing owner.
- [x] Reject designs relying solely on PID/PPID scans, kqueue NOTE_TRACK, process groups,
  inherited FDs, cooperative child exit, or check-PID-then-kill. Do not rerun the known
  rejected candidate without evidence that a concrete changed primitive addresses it.
- [x] If no viable in-scope primitive is identified, produce a bounded NO-GO report
  naming the unsatisfied properties and stop; no placeholder ownership implementation,
  no scope change, no downstream release or inferred universal impossibility claim.
- [ ] For a viable candidate, inventory failures first; test real fork/exec/double-fork,
  reparenting, direct and posix_spawn session/group changes, root exit, ignored signals,
  closed descriptors and repeated fork-vs-stop races with external effect observation.
- [ ] Root and each child-creation variant attempt a marker write at their first
  user-code step. Native primitive semantics plus trusted membership evidence establish
  ownership/confinement before that step, including spawn-vs-stop races. Self-reports,
  later PID discovery and eventual successful cleanup cannot establish this ordering;
  absent proof is unproven/NO-GO, not PASS.
- [ ] Candidate proof covers trusted identity acquisition for all members, not just
  fixture self-reported tokens. Stale generations cannot signal/adopt an unrelated live
  sentinel. Record race schedules, repetition count and primitive-level justification.
- [ ] Distinct domains permit stopping one execution while a second and the unrelated
  sentinel keep running. Normal completion requires no active member, not merely root exit.
- [ ] Retain exact sources/build hashes, declared bounds, membership/control evidence,
  process/effect timeline and rescue cleanup separately. Classification is explicit.

## Verification and change surface

2026-09-26 result: [S02 capability decision](../validation/s02/decision.md), with
[pinned source hashes](../validation/s02/sources.json). No assessed candidate satisfies
pre-effect descendant membership, complete identity-safe control and independent
owner-failure cleanup together. Conditional runtime criteria above were not run and
remain unsatisfied. Keep this issue open as a positive-proof blocker; #142/#143/#92
remain blocked. A new candidate requires primitive-level evidence before another probe.

Extend bounded fixtures under `scripts/headless-lifetime/`, retain new evidence under
`.scratch/seatbelt-supervisor/validation/s02/`. Cover L01/L02/L06/L07/L08/L10's ownership
portion. No mocks for effects/membership. S03 independently faults the resulting actual
owners; an S02 pass alone is not an owner-death or #92 pass.

## Completion and exclusions

Issue investigation may finish with NO-GO, but S03 stays blocked unless the positive
proof exists and is reviewed. No VM/root/helper entitlement installation, reduced tool
catalog or relaxed cleanup contract is authorized. Production implementation remains
#98/#99. Keep work on the selected feature worktree/branch; no further advisor request
is implied by this ticket (the earlier consultation is recorded in lifetime evidence).
