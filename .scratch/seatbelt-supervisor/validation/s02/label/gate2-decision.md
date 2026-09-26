# Seatbelt-label Gate 2: stop and adoption

Date: 2026-09-26. **UNRESOLVED: 13 of 14 cases PASS; the live setuid noise sample is
not established.** No case is NO-GO. This is bounded fixture evidence on one host, not
a closed #141. Owner loss follows the accepted continuation/adoption decision in #139.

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

- `su -Z` never enters a login flow. Its short lifetime does not establish a live
  changed-euid sample; that noise requirement stays unresolved.
- A live setuid process outside the domain with the current real uid (for example
  `sudo` in a terminal) that outlives the bound makes every stop in that window
  `unconfirmed`. This is a false negative, not a miss, and is not fixed here.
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

- [Full suite](gate2-20260926T121525850935Z/manifest.json): 14 cases, complete suite,
  **UNRESOLVED** only for live setuid noise, confirmed outer cleanup.
- [Fork race × 10](gate2-20260926T121703974922Z/manifest.json) and
  [child SIGCONT × 10](gate2-20260926T121817525390Z/manifest.json): **FIXTURE_PASS**.
- [Interruption](gate2-20260926T121927468819Z/manifest.json): **INTERRUPTED** after
  readiness as expected, audit-token rescue and cleanup confirmed.
- [Gate 1 rerun](20260926T121102Z/manifest.json): **PASS for Gate 1 only** with the
  final scanner.

| Case | Count | Result and measured observation |
| --- | ---: | --- |
| API faults | 1 | PASS; stubbed failures, sysctl fallback, pid mismatch, transient and persistent uncertain rows. |
| Fork/stop | 3 + 10 | PASS; 128 MiB touched in the parent, `confirmed_stopped`, other domain and sentinel continued. |
| Child SIGCONT | 3 + 10 | PASS; same result with child signalling allowed. |
| Noise | 1 | UNRESOLVED; zombie and setuid attempt classified, no live changed-euid sample. |
| Controller / Supervisor / combined loss | 3 | PASS; each rediscovered seven live members, stale nonce adopted nothing, effects continued until the stop. |
| Delegation | 1 | PASS; launchctl attempt failed, no delegated marker, allowed name had no endpoint. |
| Mach extension | 1 | PASS; token consumed, the control name stayed denied. |
| SwiftPM | 1 | PASS as a compatibility observation; nested `sandbox_apply` denied. |

Every native stop returned `confirmed_stopped` in 115–278 ms with zero uncertain rows,
no member left and stable effects over the five-second observation window.

Repository cargo checks are unaffected: this change touches only scripts and evidence.
