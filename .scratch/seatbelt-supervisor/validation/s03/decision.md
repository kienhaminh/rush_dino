# S03 separate Supervisor: results

Date: 2026-09-26. Host: macOS 26.5.2 (25F84), arm64. Base: S02 Seatbelt-label candidate
at `264a12f` (#141 Gate 2 FIXTURE_PASS, PR #185). Scenarios and limits are declared in
[failure-inventory.md](failure-inventory.md) before the code.

## Prototype

`scripts/headless-lifetime/supervisor/` is bounded fixture code, not the production
`crates/supervisor` (#98):

- `protocol.py`: length-prefixed frames (≤ 64 KiB), HMAC-SHA256 on every message and
  reply, a chained-HMAC append-only journal with fsync per record (bounded at 4 MiB).
- `supervisor.py`: one per task, single instance by `flock`. Launch writes a durable
  prepare record (nonce, label, T0, sleep-inclusive and wall deadlines, boot id) before
  spawning `sandbox-exec` with a deny-default profile plus the nonce label. Output goes
  to domain-private files with a journaled read cursor. Stop is the S02 `label_scan stop`
  (grace 0 s, within the 2 s allowance). A monitor enforces deadlines and marks the server
  absent after 6 s without a valid heartbeat; it never stops on owner loss. At start it
  replays the journal and adopts every active domain from kernel label evidence.
- `controller.py`: server stand-in with an atomic fsync'd ledger (request, payload digest,
  intent, receipt, pending cancel), a new server generation on every start, 2 s
  heartbeats, and reconciliation of intents without receipts through `recovery_query`.
- Named crash points (`faults/<point>` markers) SIGKILL the controller or Supervisor
  between ledger intent, journal prepare, spawn, launch record and receipt.

The label backend has no helper process: after Supervisor loss the domain root's ppid
is 1 and it remains a member, so the only owners to kill are controller and Supervisor.

## Slice 1: launch transaction and owner-loss adoption — PASS

[Evidence](slice1-20260926T132922339944Z/manifest.json): 12 cases, all PASS, outer
cleanup confirmed. Each case also runs a second labelled domain and an unsandboxed
sentinel whose effects must keep growing; the two rescue kills per case are those
controls, never the candidate domain.

| Case | Inventory | Result |
| --- | --- | --- |
| idempotency | C1, C2 | 8 concurrent controller launches plus 8 concurrent raw retries: one prepare, one receipt, one root; different payload rejected at both layers; stop 0.49 s |
| crash-controller-before-intent | C3 | No ledger entry, no prepare; explicit retry launches once |
| crash-supervisor-before-prepare | C4 | Intent reconciled `not_started` from the journal; no relaunch until an explicit retry |
| crash-supervisor-after-prepare | C5 | No members and no launcher: `unknown`; retry returns uncertainty, never relaunches |
| crash-supervisor-after-spawn | C6 | New Supervisor adopts the running domain by nonce; retry returns the same receipt; one root |
| crash-controller-after-reply | C7 | Reconciled to the journal receipt; retry is a duplicate |
| loss-controller | C8 | Workload continues; `server_absent` journaled after 6 s; no adoption needed; old generation rejected; output resumes at the cursor with contiguous sequence; stop 0.17 s |
| loss-supervisor | C9 | Root ppid 1 and still a member; new Supervisor adopts; output contiguous; stop 0.17 s |
| loss-combined | C10 | As above plus old generation rejected |
| deadline-while-down | C11 | Deadline expired during combined loss; stopped with reason `deadline` 0.27 s after restart |
| cancel-while-down | C12 | Cancel persisted in the ledger while the Supervisor was dead; enforced 0.33 s after restart |
| loss-during-stop | C13 | Both killed during stop; recovery resumes the stop only (no adoption, one `stopping` record), confirmed |

Timing: every stop confirmed within 0.17–0.49 s of the request (bound 5 s) with stable
effects over 5 s afterwards. Nothing is enforced while no RushDino process runs; C11 and
C12 enforce at the next start, as the owner-loss decision allows.

Recovery rule for a prepared record with no members: if a `sandbox-exec` for that profile
is still alive the domain stays pending and is rescanned; otherwise it is `unknown`,
never `not_started`, and never relaunched.

## Remaining slices

2. Stop triggers and fencing: C14, C15.
3. Pressure and IPC: C16–C20.
4. Journal and helper failure: C21–C26.
5. Clock, boot and sleep: C28–C30 (sleep is an operator-run step).

Replay: `python3 scripts/headless-lifetime/supervisor/s03.py [--case NAME]`.
