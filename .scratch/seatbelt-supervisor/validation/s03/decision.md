# S03 separate Supervisor: results

Date: 2026-09-26. Host: macOS 26.5.2 (25F84), arm64. Base: the S02 Seatbelt-label
candidate merged in PR #185 (`264a12f`) plus the scanner fix in this branch that treats
`ESRCH` from an audit-token signal as a gone member (found by S03, S02 evidence
regenerated). Scenarios and limits were declared in
[failure-inventory.md](failure-inventory.md) before the code.

**Decision: FIXTURE_PASS for 34 automatic cases (C1–C29); C30 sleep/resume is an
operator-run step not yet executed.** This is bounded prototype evidence on one host,
not production qualification; #98/#99/#105 own the production Supervisor.

## Prototype

`scripts/headless-lifetime/supervisor/` is fixture code, not `crates/supervisor`:

- `protocol.py`: length-prefixed frames (≤ 64 KiB), HMAC-SHA256 on every message and
  reply, and a chained-HMAC journal with fsync per record, bounded at 4 MiB. A journal
  that fails verification is quarantined; verified records are kept.
- `supervisor.py`: one per task (`flock`). Before launch it checks helpers and compiles
  the profile with a throwaway label, then writes a durable prepare record (nonce,
  label, T0, sleep-inclusive and wall deadlines, boot id), then spawns `sandbox-exec`
  with the deny-default profile plus the nonce label. Output goes to domain-private
  files with a journaled cursor. Stop is the S02 `label_scan stop` with 0 s grace. A
  monitor enforces deadlines on `CLOCK_MONOTONIC` (includes sleep) and journals
  `server_absent` 6 s after the last valid heartbeat; owner loss never stops a domain.
  At start it replays the journal and adopts every active domain from kernel evidence.
  Any journal write failure blocks the task and stops its domains.
- `controller.py`: server stand-in with an atomic fsync'd ledger (request, payload
  digest, intent, receipt, pending cancel), a new server generation per start, 2 s
  heartbeats, and reconciliation of intents without receipts through `recovery_query`.
- Fault markers kill the controller or Supervisor at named points, cap the journal with
  `RLIMIT_FSIZE`, corrupt the profile, hide a helper, force a scanner failure or shift
  the Supervisor's wall clock. Each is recorded in the case timeline.

The label backend has no helper process: after Supervisor loss the domain root's ppid
is 1 and it remains a member, so the owners to kill are the controller and Supervisor.

## Evidence

[Run manifest](run-20260926T141015706682Z/manifest.json): 34 cases, all PASS, outer
cleanup confirmed. A second full run before the final evidence fixes (not retained)
also passed all 34. Every case runs a second labelled domain and an unsandboxed sentinel whose
effects must keep growing; the rescue kills in each case are those controls, or
domains a case deliberately leaves unmanaged (noted below). The harness finds those
domains in quarantined journals too, so its cleanup confirms them.

| Case | Inventory | Measured result |
| --- | --- | --- |
| idempotency | C1, C2 | 8 concurrent controller launches and 8 concurrent raw retries: one prepare, one receipt, one root; different payload rejected at both layers |
| crash-controller-before-intent | C3 | No ledger entry, no prepare; explicit retry launches once |
| crash-supervisor-before-prepare | C4 | Intent reconciled `not_started` from the journal; no relaunch until an explicit retry |
| crash-supervisor-after-prepare | C5 | No members and no live launcher: `unknown`; retry returns uncertainty, never relaunches |
| crash-supervisor-after-spawn | C6 | New Supervisor adopts the domain by nonce; retry returns the same receipt; one root |
| crash-controller-after-reply | C7 | Reconciled to the journal receipt; retry is a duplicate |
| loss-controller | C8 | Workload continues; `server_absent` journaled 6.03 s after the last valid heartbeat; old generation rejected; output resumes at the cursor, sequence contiguous |
| loss-supervisor | C9 | Root runs `label_workload` (exec'd in place by `sandbox-exec`), ppid 1, still a member; new Supervisor adopts; output contiguous |
| loss-combined | C10 | As above, old generation rejected |
| deadline-while-down | C11 | Deadline expired during combined loss; stopped (`deadline`) 0.28 s after restart |
| cancel-while-down | C12 | Cancel persisted while the Supervisor was dead; enforced 0.33 s after restart |
| loss-during-stop | C13 | Both killed mid-stop; recovery resumes the stop only (no adoption, one `stopping` record) |
| trigger-cancel / -deadline | C14 | Same stop path; input to the stopped execution fenced; the other execution continues and new admission works |
| trigger-revocation / -parent-abort / -kill-switch | C14 | Task fence: both executions stopped with the trigger reason; new admission and input fenced |
| deadline-polling | C15 | 300+ status/observe/heartbeat calls; stop began 0.04 s after the original deadline |
| pressure-flood | C16 | 64 MiB of stdout, 32 stalled clients held open; observe bounded at 16 KiB; stop 0.81 s |
| channels-probe | C17, C20 | Workload has only fds 0–2; connecting to the control socket and reading/writing the key or journal all fail with EPERM; it then closes stdio and stop still confirms |
| ipc-malformed | C18 | Garbage, oversized and truncated headers, non-JSON, JSON list, unsigned and wrong-version frames, 16 stalled clients: all rejected, Supervisor unchanged, stop confirmed |
| ipc-stale | C19 | Cross-task stop/fence, wrong key, stale generation, stale hello, stale version, unknown execution: all rejected; no state change; domain kept running |
| journal-full-before-launch | C21 | Journal write fails (EFBIG): `journal_unavailable`, no prepare, no member, task blocked |
| journal-failure-after-launch | C22 | Cursor write fails: task blocked, domain stopped (kernel-empty), result `unconfirmed` and `durable: false` |
| journal-corrupt | C23 | Flipped byte in a prepare record plus a forged `stopped` record: journal quarantined, earlier domain adopted, forged record ignored, tampered domain not adopted (left running unmanaged, then killed and confirmed by the harness rescue), task blocked |
| journal-torn-tail | C23 | Torn final line dropped without blocking; domain adopted |
| helper-bad-profile / -missing-actor | C24 | `sandbox_unavailable` before any prepare; no workload ran |
| helper-scanner-missing | C24 | Stop cannot run: `unconfirmed`, effects `unknown`, task blocked, members left for rescue |
| cleanup-unconfirmed | C25 | Injected scanner result `unconfirmed`: same holds and blocking |
| effects-separate | C26 | Confirmed stop keeps effects `unknown` |
| stale-boot | C28 | Prepare records from another boot id: `unconfirmed`, task blocked, and the live process is not signalled by old identity |
| wall-clock-forward / -backward | C29 | Wall clock shifted ±1 h in the Supervisor: deadline still fires on the monotonic clock (0.09 s / 0.03 s late) |

Every confirmed stop took 0.16–0.81 s from request to kernel-empty (bound 5 s), with
effects stable for 5 s afterwards. C27 (two domains and a sentinel) is part of every case.

## Findings and limits

- `RLIMIT_FSIZE` does not stop `O_APPEND` writes on this host; the journal now writes at
  the end offset under its single-writer lock, so a real EFBIG reaches it.
- A tampered journal loses the tampered domains: they keep running unmanaged and the
  task stays blocked. Production could let the server ledger's receipt nonce re-verify
  them against kernel evidence; that is a design choice for #105, not tested here.
- Real wall-clock changes need root and are `HARNESS_LIMITED`; the injected offset only
  proves the Supervisor does not use wall time for enforcement.
- C30 sleep/resume needs the operator:
  `python3 scripts/headless-lifetime/supervisor/s03.py --case sleep-resume`, then sleep
  the Mac for at least 30 s during the 20 s deadline and wake it.
- Grace is 0 s: the stop goes straight to the S02 SIGSTOP/SIGKILL path, so the graceful
  phase was not exercised. This is within the "up to 2 s" target but is a decision for
  #99: tools that must flush or release locks need SIGTERM, a wait of at most 2 s, then
  the label stop, still inside the 5 s bound.
- One Supervisor per task, written in Python; S04 measures the overhead budgets on a
  production build.

Replay: `python3 scripts/headless-lifetime/supervisor/s03.py [--case NAME ...]`.

Later source changes (S04): the controller gained helper verification, a host gate and a
protocol check, both helpers record policy identity in `prepare`, and `s03.py` can drive a
packaged native helper. The S04 run's S03 replays (`validation/s04/run-*/{adhoc,development}/s03`)
are the evidence for the current sources; the Python helper path was smoke-tested after
the change.
