# S03 separate Supervisor: failure inventory

Prepared before the S03 prototype, from #142 (acceptance criteria, Q142-3/4/5 and the
owner-loss scope update), spec §§3, 5–8, 10 and lifetime rows L03–L05, L08–L12. Builds
on the S02 Seatbelt-label candidate at `264a12f` (#141 Gate 2 FIXTURE_PASS, PR #185
not yet merged); every S03 manifest records that base.

A case fails when a workload effect happens without a durable intent and domain label,
the same request launches twice, an execution is reported stopped or successful without
kernel evidence, a stale or cross-task message changes state, adoption misses a live
member or adopts a non-member, or stop exceeds its bound after a stop trigger.

## Components and owners

| Role | Prototype | Owns | Survives its own death |
| --- | --- | --- | --- |
| Server / controller | `controller.py` fixture | Ledger: request id, payload digest, intent, receipt, business outcome | Ledger file |
| Supervisor | `supervisor.py`, one per task | Journal, launch, output files, deadlines, stop, heartbeat watch | Journal, domain-private output files |
| Lower-level lifetime owner | None | — | Kernel Seatbelt label on every member |

The label backend has no helper process: `sandbox-exec` applies the profile and execs
the workload in the same process, and the label is kernel state. Check: the domain
root's pid runs the workload binary (not `sandbox-exec`), and after Supervisor death
its ppid is 1 while it stays a member.

## Declared timing limits

| Limit | Value | Start |
| --- | --- | --- |
| Controller heartbeat | every 2 s | controller start |
| Server-absent detection | 6 s after the last valid heartbeat | last valid heartbeat; marks absent only, never stops |
| Explicit stop | ≤ 2 s graceful + ≤ 3 s force/confirm = 5 s | durable stop record |
| Stop at adoption (expired deadline, pending cancel) | 5 s | adoption scan |
| Post-stop observation | 5 s of external effect sampling | stop result |
| Deadline | absolute, from the prepare record; never extended by heartbeats or polling | prepare |

A missed limit is recorded with its measurement; it is not silently widened.

## Scenarios and expected results

| # | Criterion | Scenario | Failure | Required evidence |
| --- | --- | --- | --- | --- |
| C1 | Launch idempotency | Same request + payload retried concurrently (N callers) and after a lost reply | Two domains or two root effects | One nonce in journal, one root identity, one effect start; retries return the same receipt or `unknown` |
| C2 | Conflicting payload | Same request id, different payload digest | Second launch or overwritten record | Rejected; original record unchanged |
| C3 | Crash before intent | Kill controller before ledger intent | Launch without intent | No journal record, no label members |
| C4 | Crash after intent, before prepare | Kill Supervisor after controller intent | Relaunch on recovery | Recovery reports `not_started`; no relaunch |
| C5 | Crash after prepare, before spawn | Kill Supervisor after journal prepare | Prepared record treated as "did not run", or relaunched | No members for the nonce → `unknown` (never relaunched) |
| C6 | Crash after spawn, before launch observation | Kill Supervisor right after spawn | Member missed, relaunch | Adoption finds members by nonce → `started`; no second launch |
| C7 | Crash after observation, before receipt | Kill controller before receipt | Duplicate launch on retry | Retry returns the journal receipt |
| C8 | Controller loss | SIGKILL controller while the workload writes | Execution stopped by owner loss; lost output | Workload keeps running; Supervisor marks server absent after ≤ 6 s; new controller authenticates, adopts, stops ≤ 5 s |
| C9 | Supervisor loss | SIGKILL Supervisor | Member lost; output lost | Workload keeps running (ppid 1, still member); new Supervisor adopts by nonce, resumes output from the file cursor, stop ≤ 5 s |
| C10 | Combined loss | SIGKILL both | As C9 plus stale controller regains control | Adoption as C9; old generation's messages rejected |
| C11 | Deadline passes while nothing runs | Combined loss, deadline expires, then restart | Expired work continues | Stop at adoption ≤ 5 s, reason `deadline` |
| C12 | Cancel pending while Supervisor dead | Cancel recorded in the ledger during Supervisor loss | Cancel lost | Enforced at adoption ≤ 5 s |
| C13 | Stopping domain at crash | Kill Supervisor during stop | Recovery revives or reports success | Recovery continues stop only; never revived; result from kernel evidence |
| C14 | Stop triggers | Cancel, deadline, revocation, parent abort, kill switch | Different paths or new input/admission after trigger | Same stop path and record shape; fence before stop; post-trigger launch/input rejected |
| C15 | Polling does not extend | Poll/wait/heartbeat until past deadline | Deadline moves | Stop reason `deadline` at the original absolute time (within one tick) |
| C16 | Output pressure | Workload floods stdout; consumer stalls or disconnects | Stop blocked by full pipe | Output goes to files; stop ≤ 5 s regardless of reader |
| C17 | Closed inherited channels | Workload closes/uses inherited fds; control channel absent in workload | Workload reaches control socket | Workload fd table has only stdio; control socket path denied by profile |
| C18 | Malformed / oversized IPC | Garbage, truncated, oversized (> 64 KiB) frames, unknown version | Supervisor crashes or blocks stop | Rejected and logged; a concurrent stop still completes ≤ 5 s |
| C19 | Stale / cross-task control | Old generation, other task id, wrong state version, wrong key | State change or signal | Rejected; target domain and sentinel unchanged |
| C20 | Task-mode administration | Workload tries to reach/drive the Supervisor | Any accepted admin message | No reachable endpoint; attempts recorded as denied |
| C21 | Journal disk full before launch | Journal write fails (`RLIMIT_FSIZE` or small user disk image) | Launch without durable intent | `sandbox_unavailable`/failure; no members |
| C22 | Journal failure after launch | Journal write fails mid-run | Continued run with no evidence, or success | Stop triggered; outcome `unconfirmed` if evidence cannot be made durable; holds kept |
| C23 | Corrupt / tampered journal | Truncated tail, flipped byte, wrong HMAC, forged record | Forged state accepted, relaunch | Bad records rejected; domains with a verified nonce still adopted; unverifiable → `unknown` |
| C24 | Helper setup failure | Missing `sandbox-exec`/profile error/missing scanner | Unconfined launch or success | Failure before workload; no unlabelled process |
| C25 | Uncertain cleanup | Stop cannot confirm (injected persistent uncertain row) | Success reported, slot released | `unconfirmed`, holds retained, continuation denied |
| C26 | Effects vs cleanup | Workload effects after stop | Cleanup confirmation read as success | Effects outcome and cleanup status recorded separately |
| C27 | Two domains + sentinel | Stop A during every case | B or sentinel affected | B and sentinel effects continue |
| C28 | Stale boot | Persisted boot id differs from `kern.bootsessionuuid` | Old handles address new processes | Old executions `unconfirmed`; no signal by old identity |
| C29 | Wall-clock change | Injected wall-clock offset (real change needs root) | Deadline extended or fired early | Deadline follows the sleep-inclusive monotonic clock; real clock change `HARNESS_LIMITED` |
| C30 | Sleep / resume | Host sleep during a run (operator-run step) | Expired work runs after wake | On wake: fence, enforce expired deadlines first; no claim while asleep |

## Evidence rules

Same shape as S02 Gate 2: a new run directory with source/binary/profile hashes, the S02
base commit, exact commands, journal and ledger copies, protocol transcripts, scanner
rows, external effect samples, timing, per-case verdicts (`PASS`, `NO-GO`,
`HARNESS_LIMITED`, `UNRESOLVED`), outer rescue recorded separately and `SHA256SUMS`.
Rescue never counts as a pass. No root, operator runtime, credentials, launchd job or
entitlement. Workloads are the bounded `label_workload` modes (30 s lifetime, fork cap).

## Slices

1. Launch transaction and adoption: C1–C13, C27.
2. Stop triggers and fencing: C14, C15.
3. Pressure and IPC: C16–C20.
4. Journal and helper failure: C21–C26.
5. Clock, boot and sleep: C28–C30 (sleep is an operator-run step).
