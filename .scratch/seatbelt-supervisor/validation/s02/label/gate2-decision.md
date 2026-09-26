# Seatbelt-label Gate 2: stop and adoption

Date: 2026-09-26. **FIXTURE_PASS: all 14 cases PASS.** This is bounded fixture evidence
on one host, not a closed #141; production Supervisor and distribution qualification
remain S03/S04. Owner loss follows the accepted continuation/adoption decision in #139.

## Scope

The runner covers real fork/stop and child-SIGCONT races, independent domains and an
unrelated sentinel, noise, controller/Supervisor/combined loss with kernel-label
rediscovery, stale nonce/generation, launchctl/allowed-name delegation attempts,
Mach extension consumption, and SwiftPM compatibility. API failure regressions run
separately with stubbed process APIs before the native cases.

The controller and Supervisor are disposable stand-ins. Their loss validates label
rediscovery only; no production authentication, durable admission, deadline recovery,
output reattachment or crash-consistent launch protocol is qualified here.

## Scanner corrections from the first run

The first full run returned NO-GO: every native stop was `unconfirmed` with 166–168
uncertain rows. All of them were root-owned boot-time daemons for which
`PROC_PIDTBSDINFO` returns EPERM, so their birth time was unknown and they counted as
in scope. The scanner now reads uid, real uid, ppid, status and start time through
`sysctl KERN_PROC_PID`, which works for every process without privilege. A process born
before T0 cannot carry the label; unknown birth and current-real-uid setuid rows born at
or after T0 remain uncertain, so the contract is unchanged.

A later run failed one child-SIGCONT case because `/bin/ps`, a setuid tool started by an
unrelated app, was alive only during the single final pass. The final pass is now
retried within the five-second bound; confirmation still requires a fully clean final
pass, and a persistent uncertain row still returns `unconfirmed` at the deadline. Both
changes have fault tests in `label_scan_faults.c` and entries in `failure-inventory.md`.

The SwiftPM fixture failed before any nested sandbox because the profile denied the Xcode
license plist, the xcode-select link and `/Library/Apple`, and SwiftPM wrote to the
operator's temp and module cache directories. The fixture now allows those reads and runs
SwiftPM with private `HOME`, `TMPDIR` and `CLANG_MODULE_CACHE_PATH` in the work directory.

Current-user set-id processes (euid 0, our real uid: `sudo`, `top`, `ps`) have no
readable audit token, so a long-lived one outside the domain made every stop in its
lifetime `unconfirmed`. Parent attribution was rejected after review: the domain root's
parent is the unsandboxed Supervisor, and `ptrace` attach reparents to the tracer. The
scanner now classifies any live row without an audit token with `sandbox_check(pid)`,
bracketed by two reads of the monotonic `p_uniqueid`; a changed id or a dead pid discards
the result. A pid-only member (label allowed, control denied) stays uncertain, blocks
confirmation and is never signalled. Set-id exec is denied inside the domain profile
(Gate 1 `setuid`), so such a row would be a real escape. The noise case now runs a live
`/usr/bin/top -l 32 -s 1` (euid 0, our real uid, no authentication) started after T0 and
alive through the stop, then kills it by pid after checking its birth time.

S03 found that a member exiting between classification and its signal made
`proc_signal_with_audittoken` return `ESRCH`, which was counted as a signal error and
turned a clean stop `unconfirmed`. `ESRCH` now marks that identity gone; other signal
failures still block confirmation. All retained runs below use this scanner.

## Implemented corrections

- Failed/truncated PID enumeration is not an empty domain; bounded buffer retries and
  error evidence block confirmation.
- Missing metadata and inaccessible remembered identities remain uncertain; remembered
  members are checked by audit-token generation, not numeric PID alone.
- The stop loop reserves time for force, retains per-pass evidence, and cannot confirm
  after its declared five-second deadline.
- Fork workloads retain and touch real memory at `-O1`; every fixture process records
  its own audit identity before effects. These records supplement kernel membership.
- Stop evidence includes effects during the call and after the five-second observation
  window, plus a final check after identity queries. Torn final identity logs prevent
  cleanup confirmation. Outer rescue is recorded independently.

## Limits kept explicit

- `sandbox_check(pid)` and `PROC_PIDUNIQIDENTIFIERINFO` (flavor 17, struct declared
  locally) are private SPI, like `sandbox_check_by_audit_token`; #143 owns that risk.
- The live set-id sample is one binary (`top`). If a case is interrupted before its
  rescue, `top` exits on its own within 32 seconds.
- SwiftPM's nested `sandbox_apply` is denied inside the domain, so SwiftPM cannot run
  in an execution. This is the known compatibility cost, not a membership result.
- A consumed Mach extension is tested against this policy, which contains no
  extension-based Mach grant. Other extension classes and broader policies are untested.
- Thirteen repetitions per race (3 in the suite, 10 in a separate run), one host/build, 128 MiB touched memory and a
  five-second observation window are bounded evidence, not universal kernel guarantees.

Replay: `python3 scripts/headless-lifetime/label/gate2.py`.
Interruption: append `--case race --repetitions 1 --interrupt-after-ready` (expected
nonzero with `INTERRUPTED`, separate rescue and confirmed fixture cleanup).

## Retained results

Host: macOS 26.5.2 (25F84), arm64, SDK 26.2; workload compilation `-O1`. All runs use
the same final sources; each manifest and `sources/` snapshot carries their hashes.

- [Full suite](gate2-20260926T134918342490Z/manifest.json): 14 cases, complete suite,
  **FIXTURE_PASS**, confirmed outer cleanup.
- [Fork race × 10](gate2-20260926T135102511530Z/manifest.json) and
  [child SIGCONT × 10](gate2-20260926T135219154226Z/manifest.json): **FIXTURE_PASS**.
- [Interruption](gate2-20260926T135327012322Z/manifest.json): **INTERRUPTED** after
  readiness as expected, audit-token rescue and cleanup confirmed.
- [Gate 1 rerun](20260926T134848Z/manifest.json): **PASS for Gate 1 only** with the
  final scanner.

| Case | Count | Result and measured observation |
| --- | ---: | --- |
| API faults | 1 | PASS; stubbed failures, sysctl fallback, transient and persistent uncertain rows, pid classification with reuse, exit, pid-only member and bad results. |
| Fork/stop | 3 + 10 | PASS; 128 MiB touched in the parent, `confirmed_stopped`, other domain and sentinel continued. |
| Child SIGCONT | 3 + 10 | PASS; same result with child signalling allowed. |
| Noise | 1 | PASS; zombie gone, live `top` (euid 0, our real uid, born after T0) foreign by pid check before and after the stop, then killed. |
| Controller / Supervisor / combined loss | 3 | PASS; each rediscovered seven live members, stale nonce adopted nothing, effects continued until the stop. |
| Delegation | 1 | PASS; launchctl attempt failed, no delegated marker, allowed name had no endpoint. |
| Mach extension | 1 | PASS; token consumed, the control name stayed denied. |
| SwiftPM | 1 | PASS as a compatibility observation; nested `sandbox_apply` denied. |

Every native stop returned `confirmed_stopped` in 108–167 ms with zero uncertain rows,
no member left and stable effects over the five-second observation window.

Repository cargo checks are unaffected: this change touches only scripts and evidence.

Later source changes (S04): `label_workload.c` gained `chatty`, `flood`, `probe` and `exec`
modes and `gate2_support.py` a prebuilt-binary override, so the source hashes above no
longer match `dev`. The S04 run's Gate 2 replays (`validation/s04/run-*/{adhoc,development}/gate2`)
are the evidence for the current sources.
