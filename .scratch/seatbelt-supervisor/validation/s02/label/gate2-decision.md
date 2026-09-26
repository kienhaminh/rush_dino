# Seatbelt-label Gate 2: stop and adoption

Date: 2026-09-26. **NO-GO for candidate qualification on this host.**
Gate 2 is implemented; this is not a positive #141 result. #142/#143/#92 remain
blocked. Owner loss follows the accepted continuation/adoption decision in #139.

## Scope

The runner covers real fork/stop and child-SIGCONT races, independent domains and an
unrelated sentinel, noise, controller/Supervisor/combined loss with kernel-label
rediscovery, stale nonce/generation, launchctl/allowed-name delegation attempts,
Mach extension consumption, and SwiftPM compatibility. API failure regressions run
separately with stubbed process APIs before the native cases.

The controller and Supervisor are disposable stand-ins. Their loss validates label
rediscovery only; no production authentication, durable admission, deadline recovery,
output reattachment or crash-consistent launch protocol is qualified here.

## Why the candidate is still NO-GO

The scanner now retains uncertain live processes whose metadata cannot be inspected,
including processes without a known creation time. On this host, system/root process
metadata failures leave many such rows after all observed fixture members have stopped.
Their absence from the fixture registry cannot establish that they are outside the
domain. The scanner therefore reports `unconfirmed`, rather than claiming an empty
domain from an incomplete view. Filtering unknown rows or resetting T0 at adoption
would weaken the contract and is not implemented.

The bounded fixtures show effects stopping and independent controls continuing. That
is useful evidence, but it does not establish complete membership/empty confirmation.
Next #141 work must justify a complete view or an authoritative way to exclude these
unknown identities, and then rerun the retained cases. Distribution of private SPI and
deprecated sandbox-exec remains #143's separate decision.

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
- SwiftPM setup failures cannot count as a nested-sandbox result. In particular, an
  xcrun SDK/license error under this policy is not evidence that nested sandboxing ran.
- A consumed Mach extension is tested against this policy, which contains no
  extension-based Mach grant. Other extension classes and broader policies are untested.
- Three scheduled repetitions per race, one host/build, 128 MiB touched memory and a
  five-second observation window are bounded evidence, not universal kernel guarantees.

Replay: `python3 scripts/headless-lifetime/label/gate2.py`.
Interruption: append `--case race --repetitions 1 --interrupt-after-ready` (expected
nonzero with `INTERRUPTED`, separate rescue and confirmed fixture cleanup).

## Retained results

Host: macOS 26.5.2 (25F84), arm64, SDK 26.2; workload compilation `-O1`.

- [Full suite manifest](gate2-20260926T115303423135Z/manifest.json): **14 cases,
  NO-GO**, complete suite and confirmed outer cleanup. Its
  [checksums](gate2-20260926T115303423135Z/SHA256SUMS) cover 317 files, including nine
  exact source snapshots. All source hashes match the delivered implementation.
- [Interruption manifest](gate2-20260926T115550369449Z/manifest.json): **INTERRUPTED**
  after readiness, no later case started, audit-token rescue and cleanup confirmed.
- [Gate 1 rerun](20260926T115107Z/manifest.json): **PASS for Gate 1 only**, with the
  final scanner source hash. Its existing one-profile/one-payload limits remain.

| Case | Count | Result and measured observation |
| --- | ---: | --- |
| API faults | 1 | PASS; failed/truncated enumeration, inaccessible metadata/identities, generation and JSON regressions use stubbed APIs. |
| Fork/stop | 3 | NO-GO; 128 MiB touched and resident in parent, observed members stopped, other domain and sentinel continued. |
| Child SIGCONT | 3 | NO-GO; same conservative stop result under child signalling. |
| Noise | 1 | NO-GO; zombie/setuid-attempt evidence retained; live changed-euid coverage unresolved. |
| Controller / Supervisor / combined loss | 3 | NO-GO for stop; each rediscovered seven live known members with no membership errors or stale-nonce member. Effects continued after owner loss. |
| Delegation | 1 | NO-GO for stop; launchctl attempt returned failure, no delegated marker, allowed synthetic name lookup returned no endpoint. |
| Mach extension | 1 | NO-GO for stop; token consumed, candidate label predicate remained a member under this profile. |
| SwiftPM | 1 | UNRESOLVED; xcrun SDK/license check failed under the fixture policy before nested sandbox qualification. |

All twelve native stop cases had no known member remaining, stable effects after stop,
and continuing negative-control effects. Each retained **166–168 uncertain rows** and
returned `unconfirmed`, with terminal scans completing in 5.025–5.088 seconds. Those
observations do not satisfy the five-second confirmed-stop requirement.

The canonical logs are losslessly compressed; per-case metadata retains the original
log hashes and paths. Both checksum and decompressed-hash checks passed. Earlier
implementation/debugging runs are not qualification evidence.

Repository checks: `cargo check --workspace`, `cargo clippy --workspace -- -D warnings`
and `cargo test --workspace` passed (447 tests). Clippy/tests used `RUSTC_WRAPPER=`
after the configured sccache failed with EPERM; tests required execution outside the
outer tooling sandbox. No repository cargo configuration was changed.
