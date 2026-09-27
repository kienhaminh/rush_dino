# Owned process lifetime for headless execution

Status: normative lifetime requirements for bounded H02 validation.
The user selected Seatbelt plus a separate Supervisor on 2026-09-26; the
[implementation specification](../seatbelt-supervisor/spec.md) defines that split.
The native ownership primitive and production qualification remain blocked.

Parent: [headless specification](spec.md), §§7, 9, 14–15.
Decision: [accepted ADR 0006](../../docs/adr/0006-headless-runtime-and-agent-command-interface.md).
Blocking ticket: [H02 / #92](issues/02-validate-macos-confinement.md).
Evidence: [candidate NO-GO](validation/h02/decision.md).
Inspected baseline: `bfa1634` on `feat/headless-command-interface`.

## 1. Problem and outcome

The tested Seatbelt/process-group candidate enforces resource restrictions in the
measured fixtures, but does not bind all descendant lifetimes to the execution.
Original-group cancellation leaves a `setsid()` descendant writing; supervisor
SIGKILL leaves both the root and detached descendant writing. These are H02 R6/R8.

An admitted execution must retain control of every process it creates until confirmed
termination. Cancellation, expiry, authority revocation and the kill switch must trigger
bounded shutdown. Owner failure does not stop the execution; the next start adopts it
(see the Supervisor spec owner-loss decision). A receipt acknowledging cancellation is distinct from evidence
that execution has stopped. Existing resource confinement requirements still apply.

This addendum specifies the ownership contract and how to qualify its implementation.
The mechanism that enforces it on macOS is an unresolved validation deliverable.

## 2. User stories

1. As an operator, I want Stop to stop all work started by a task, so that it cannot continue changing my project afterward.
2. As an operator, I want expired or revoked tasks to stop, so that their access does not outlive my permission.
3. As an operator, I want interrupted execution to be contained when RushDino crashes, so that unattended work cannot continue indefinitely.
4. As an agent, I want reliable execution handles across bounded waits, so that I can observe and control the work I started.
5. As an operator, I want uncertain cleanup to remain visible, so that I do not mistake a lost connection for completed work.
6. As an operator, I want restart recovery to preserve completed effects without repeating commands, so that interrupted work does not produce duplicate changes.
7. As an operator, I want stopping one task to preserve unrelated tasks and applications, so that cancellation has a precise boundary.
8. As an operator, I want unsupported execution to fail before launch, so that a missing backend cannot silently weaken task restrictions.

## 3. Boundary and invariants

An **ownership domain** is the backend's enforceable set of processes belonging to an
execution, including descendants. It is not defined by a snapshot of PIDs, a process
group, the current parent PID, or the presence of an inherited descriptor.

The **controller** admits and records commands. The **lifetime owner** enforces the
domain's lifetime and shutdown. These are logical roles; a separate helper alone is
not evidence of enforcement. The backend must explain what stops work if that helper
also crashes, is killed, or loses its control connection.

- Membership and resource confinement must apply before the workload's first effect.
  Fork, exec, session/group changes, double-fork and reparenting cannot remove membership.
- A workload cannot create an unowned process through an ambient service, another
  launcher or operator endpoint. Such delegation must be denied or separately admitted
  into a proven ownership boundary before any delegated work runs.
- Controller loss initiates bounded shutdown of its active domains. Lifetime-owner
  failure cannot disable the enforced shutdown bound. Qualify each actual owner role.
- Closing inherited descriptors, ignoring signals, or filling output pipes cannot
  disable termination. No cleanup guarantee may require workload cooperation.
- Ownership/control identities must resist stale handles and PID reuse. PID/start-time
  observations are diagnostics; the backend must prove how control avoids the race
  between checking an identity and acting on it.
- Stop prevents new admissions in the affected task/domain, including concurrent
  launches. A child racing with stop is either rejected or included in shutdown.
- Completion of the root program is insufficient if an owned descendant is active.
  Returning from `exec.script` leaves its process handles owned until they stop/expire.
- Confirmed termination is required before releasing process slots or claiming clean
  terminal cancellation. Preserve effects already completed; cancellation is not rollback.
- Deliberately detaching work into a background lifetime requires separate authority;
  it is not provided by `setsid()`, a dropped connection, or a successful root exit.

## 4. Internal contract

Extend the existing supervisor/admission design behind `SystemBroker`; command names
and top-level scopes remain `exec` and `execution`. This is no new agent command scope.
The following are required operations, not prescribed Rust trait or public API names.

| Operation | Required contract |
| --- | --- |
| Check availability | Identify backend/version, supported host and packaging mode, ownership guarantees and effective limits. Return `sandbox_unavailable` before launch when a required guarantee is unavailable. |
| Prepare domain | Bind task/execution/request identity, grant version, controller generation, confinement policy and absolute deadline to an opaque domain identity. Preparation cannot run workload code. |
| Start | Persist launch intent; establish enforceable membership before effects; bind the admitted launch to the same domain and request identity. Return its existing execution/session handle. Lost acknowledgement must not cause a second launch. |
| Observe | Authenticate the owner/domain generation and return liveness, output cursor, deadline and evidence. Root exit, EOF and lost control contact alone do not prove domain termination. |
| Stop | Accept an authenticated, idempotent stop request with reason and bounded grace. Block admission/input, revoke task authority as appropriate, then terminate all members and confirm the domain cannot produce further process effects. |
| Recover | Compare durable intent/receipt with authenticated backend ownership evidence. Reattach only to a verified identity; otherwise preserve uncertainty or record confirmed stoppage. Never relaunch as recovery. |

Existing resource grants continue to govern paths, environment, network and secrets.
Only the trusted controller/lifetime owner can administer domains. Task credentials
cannot extend a deadline, change membership or obtain owner-level control. Cross-task
handles are rejected. Loss/revocation of controller credentials does not disable
independent deadline enforcement or the shutdown path.

### Timing

Use the parent spec's task/process deadlines. Backend evidence must declare finite
values for owner-loss detection, graceful termination, forced termination confirmation,
and an external observation window before running its acceptance suite. Report
measured times against those limits. Polling timeout never extends a deadline.

These values are M0 outputs to pin in the backend decision; this draft does not invent
a production timing guarantee before it is measured. A timeout or inability to
confirm termination is a failed cleanup check, never a successful stop.

## 5. Lifecycle, persistence and recovery

Retain the parent spec's lifecycle and guarded version transitions. Track ownership
and cleanup evidence separately from the business outcome; do not add a competing
Plan lifecycle.

| Observation | Required behavior |
| --- | --- |
| Stop accepted | Return request receipt; expose `cancel_requested` until cleanup is resolved. |
| Domain confirmed stopped | Record termination evidence, close session and settle the appropriate cancelled/expired/failed outcome. A normal successful exit also requires no active owned descendants. |
| Cleanup fails or ownership cannot be verified | Expose explicit cleanup failure/`unknown` as appropriate; block affected task continuation, keep process slots reserved and retain partial effects. |
| Owner dies before receipt persistence | Recover from the recorded intent and backend evidence; do not infer that launch never occurred. |
| Domain stopped but operation effects uncertain | Preserve `unknown` effect status; stoppage evidence alone cannot establish operation success. |
| Reconciliation abandons uncertain effects | Preserve history; abandonment does not release slots or authorize continuation while a process may still act. |

Use the command execution/session records planned by H05/H08/H15 for durable task,
request, execution and domain identity; backend/version; controller/owner generation;
grant version; deadline; stop reason/time; cleanup outcome and immutable evidence refs.
The backend may need its own recoverable ownership state, documented in its decision.
Raw OS identifiers are diagnostic metadata, not reusable authority. Tokens/secrets
must not appear in evidence. No database migration is introduced by this spec.

## 6. Existing seams and implementation boundaries

- `crates/server/src/system_broker.rs` is the existing broker integration seam.
  Production admission and command supervision belong to H05/H08/H09/H15.
- `crates/server/src/coding_agents/claude_code.rs` currently uses `kill_on_drop(true)`
  and `process_group(0)`. That path is not proof of this stronger contract; broad
  migration of existing coding-agent execution is outside this validation addendum.
- `scripts/headless-confinement/` is the real-process M0 seam. Extend its scenario
  inventory before implementing a candidate. Preserve the original failed evidence.
- Production qualification must subsequently use real server admission, CLI/structured
  adapters, packaged owner components, fixture credentials and a temporary
  `RUSHDINO_HOME`. A disposable probe pass does not establish production integration.

## 7. Acceptance scenarios

Run real processes with observable file mutations and owned network fixtures where
granted. External observation must begin before the fault and continue through the
declared shutdown bound and observation window. Record process/domain evidence as
well as effect cessation: a marker that stops changing alone is insufficient.

| ID | Scenario | Required observation |
| --- | --- | --- |
| L01 | Cancel a root with child/grandchild processes | All members stop within declared bounds; no later fixture effects. |
| L02 | Child calls `setsid`, changes group, double-forks or is reparented | Ownership persists; cancellation stops every member. |
| L03 | Kill controller with SIGKILL while descendants mutate | Execution keeps running within policy/deadline; after restart recovery adopts the complete domain, stop still works, no duplicate launch; evidence distinguishes each role. |
| L04 | Kill/crash Supervisor and server (separately and combined); break control connection | Membership survives in kernel evidence; restart adopts the same domain with no false member or miss; expired deadline or pending cancel is enforced immediately on adoption. |
| L05 | Expiry, grant revocation, parent abort and kill switch | Each trigger follows the same bounded stop contract. Prototype triggers precede later production kill-switch integration. |
| L06 | Root exits successfully while descendants remain; script returns a process handle | Descendants remain owned; root/script completion cannot release active process slots. |
| L07 | Race repeated forks and concurrent launch against stop | No unowned launch or descendant survives; record the race schedule and repetitions. |
| L08 | Ignore graceful signals, close inherited FDs, flood output, stall controller | Forced shutdown works independently of workload cooperation and output consumption. |
| L09 | Restart between intent, launch, acknowledgement and terminal persistence | No duplicate launch; verified reattachment or explicit stopped/unknown outcome. |
| L10 | Use stale generation/handle, cross-task identity or reused PID | No unrelated process is signalled or adopted. Include an unrelated live sentinel and document primitive-level ownership guarantees; random PID churn alone is insufficient proof. |
| L11 | Backend missing, setup/signing failure or ownership establishment fails | No unconfined workload starts; structured unavailable/failure evidence retained. |
| L12 | Failure to confirm cleanup by the deadline | No false cancelled/succeeded result, no slot release, no automatic replay or affected-task continuation. |
| L13 | Launch through another local service/endpoint | Denial or proven membership before effects; no detached delegated workload. |
| L14 | Rerun all H02 confinement and useful coding fixtures in packaged mode | Existing file/network/credential boundaries still hold; edit/build/check remains usable. |

An outer test harness must clean up disposable fixtures even after failure. Its rescue
cleanup is recorded separately and cannot satisfy the candidate's shutdown contract.
Never open the operator's real runtime home or credentials. Retain source/build hashes,
host/backend/signing versions, timing limits, commands, identity/event traces, effect
digests, outcomes, cleanup results, checksums and an exact replay command outside temp homes.

## 8. Delivery and gate

1. **H02 follow-up:** extend the failure inventory with L01–L14 and document candidate
   membership, control identity, failure ownership, supported APIs and packaging.
   Assess primary platform documentation during candidate selection; do not infer
   guarantees merely from the name of a service or sandbox API.
2. **H02 feasibility:** implement the bounded candidate probe and retain measured
   evidence. Missing prerequisites are `HARNESS_LIMITED`; an observed contract failure
   is `NO-GO`. Neither opens M1. Unsupported hosts stay unavailable.
3. **Backend decision:** pin the successful mechanism, timing limits, supported host
   and distribution constraints with the evidence. Until then #92 remains open and
   #93–#120 retain their existing dependency gates.
4. **Production integration:** H08/#98 implements contained launch, H09/#99 implements
   stop/session behavior, H15/#105 implements recovery and H17/#107 qualifies the full
   path. H28–H30 later qualify background service ownership without weakening this contract.

The [Supervisor ticket plan](../seatbelt-supervisor/issues/README.md) decomposes H02
into four bounded validation tickets. Production remains owned by H08/H09/H15/H16/H17;
no Phase 1 implementation is added to this branch's scope. Only unblocked validation
work may be `ready-for-agent`; #92 and downstream production gates remain blocked.

## 9. Out of scope

- Qualifying an unmeasured lifetime primitive or declaring all macOS backends unsuitable.
- Linux, remote execution, VM/container adoption, privileged installation or new
  distribution entitlements without a separate evaluated decision where needed.
- Implementing Phase 1 budgets, traces, kill switch or Epochs under this addendum.
- New agent-facing commands, new command scopes, PTY mode or persistent script VMs.
- Changing Plan/Playbook semantics, enabling JEV or enabling background service mode.
- Rolling back completed writes or recalling already accepted remote effects.
- Treating PID scans, process-group signals, a private FD or eventual restart cleanup
  as sufficient proof of the ownership contract.
