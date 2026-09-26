# S04 packaged Supervisor: results

Date: 2026-09-26/27. Host: macOS 26.5.2 (25F84), arm64 (Apple silicon, 8 cores), Xcode
SDK 26.2, rustc 1.93.1, Apple clang 17.0.0. Scenarios and budgets were declared in
[failure-inventory.md](failure-inventory.md) before the code. Evidence:
[run-20260926T171525Z](run-20260926T171525Z/summary.json) at commit `69dc9ea9` (clean
`scripts/`), 12 MiB, 2,300 checksummed files.

**Decision: FIXTURE_PASS for ad-hoc and Apple Development + hardened runtime on this
host; Developer ID/notarized is HARNESS_LIMITED (no Developer ID certificate or notary
profile).** Launch and memory budgets are met with wide margins; the build budget is met
in three of four measurements, the one miss coinciding with an equal Seatbelt-only
slowdown under high host load. Recommendation below.

## What was packaged

`supervisor-native/` is a disposable Rust helper (own Cargo workspace, `hex`, `hmac`,
`libc`, `serde_json`, `sha2` pinned to the root lockfile versions) that implements the S03
protocol, journal and fault markers; it is not the production `crates/supervisor` (#98).
`package.py` builds `RushDinoS04.app` with `Contents/MacOS/rushdino-supervisor-probe`,
`Contents/Helpers/label_scan` and `Contents/Helpers/label_workload`, signs the nested
binaries then the bundle, and records cdhashes and designated requirements.

Trust chain tested:

- The controller refuses to run off macOS 26 arm64, then only spawns the helper from an
  absolute path after
  `codesign --verify --strict -R=<pinned designated requirement>` and a pinned cdhash,
  then requires protocol version 1 in `hello`. Because the helper is the bundle's main
  executable, strict verification also seals the nested scanner and workload.
- The helper pins the scanner's SHA-256 and re-checks it before every scan or stop.
- All helper and scanner subprocesses use absolute paths; `PATH` is never consulted.

## Results per signing mode

Both modes: package verify `codesign --verify --strict --deep` OK; S03 suite against the
native helper **34/34 PASS**; S02 Gate 2 with the bundled scanner **14/14 FIXTURE_PASS**
(race and child-SIGCONT ×3 each, noise with live set-id `top`, adoption, delegation,
extension, SwiftPM); identity cases **11/11 PASS**; outer cleanup confirmed.

| Identity case | Inventory | Result (both modes) |
| --- | --- | --- |
| verified-helper | P1, P8 | Strict verification, cdhash and protocol OK (verify 17 ms ad-hoc, 39 ms development); launch with grants + confirmed stop; the prepare record's `profile_sha256` matches the profile file and lists the granted read/write paths |
| replaced-helper (`/usr/bin/true` copied over) | P2 | `sandbox_unavailable: helper-signature`, no helper process, no journal, no domain |
| modified-helper (one flipped byte) | P2 | Same |
| missing-helper / relative helper path | P3 | `sandbox_unavailable: helper-missing`, nothing spawned |
| protocol-mismatch | P4 | Helper answered protocol 2: `sandbox_unavailable: protocol-mismatch`, no start sent, no prepare |
| replaced-scanner-before-start | P5 | Bundle seal broken: `helper-signature` before the helper runs |
| replaced-scanner-running | P5 | Scanner swapped after start: `sandbox_unavailable: scanner-mismatch`, no prepare |
| path-untrusted | P6 | Fake `label_scan`, `sandbox-exec`, `codesign`, `ps`, `true` first on PATH: never executed; launch and stop confirmed |
| unsupported-host-version / -arch | Q1 | Injected host `25.6/arm64` and `26.5.2/x86_64`: `sandbox_unavailable: unsupported-host`, no helper spawned, no journal |

Hardened runtime (P7): every private or undocumented API used by the scanner and helper
(`sandbox_check_by_audit_token`, `sandbox_check` by pid, `proc_pidinfo` flavor 17,
`proc_signal_with_audittoken`, `task_name_for_pid`/`TASK_AUDIT_TOKEN`) and the
`sandbox-exec` spawn behaved the same as ad-hoc: no verdict differed.

## Measurements

Host load: the operator paused a local VM for the run; browser and system daemons still
kept the 1-minute load average at 3.8–6.2 during the measurement sections (inventory
target: below 4; the runner waited up to 10 minutes for it and then proceeded). Launch
and memory margins are far larger than this noise; build overhead is within it.

| Metric | ad-hoc | development (hardened) | Budget |
| --- | --- | --- | --- |
| Warm launch to first workload effect, p50 / p95: direct | 3.5 / 4.5 ms | 3.8 / 5.4 ms | — |
| Seatbelt only | 10.8 / 15.0 ms | 13.0 / 19.3 ms | — |
| Seatbelt + Supervisor (warm helper) | 27.5 / 31.3 ms | 28.1 / 33.6 ms | — |
| **Added p95 vs direct** | **26.8 ms** | **28.2 ms** | ≤ 100 ms |
| Fresh helper (verify + spawn + hello + launch), p50 / p95 | 59.0 / 60.9 ms | 78.5 / 81.6 ms | — |
| of which verify + start, p50 | 32.2 ms | 49.4 ms | — |
| Two concurrent tasks, launch p50 / p95 | 28.7 / 34.3 ms | 35.2 / 68.2 ms | — |
| Stop to confirmed, one task p50 / p95 | 123 / 132 ms | 130 / 135 ms | ≤ 5 s |
| Stop, two concurrent tasks p50 / p95 | 129 / 138 ms | 140 / 190 ms | ≤ 5 s |
| **Helper idle RSS** | **1.8 MiB** | **1.9 MiB** | ≤ 30 MiB |
| Helper busy RSS max / CPU (2 executions, observe loop) | 2.7 MiB / 2.0 % | 2.8 MiB / 1.2 % | — |
| Idle CPU | < 0.1 % | 0.2 % | — |
| 64 MiB stdout: direct / Seatbelt / Supervisor | 1720 / 1166 / 921 MiB/s | 2005 / 1437 / 693 MiB/s | — |
| Offline clang build, median of 3: direct / Seatbelt / Supervisor | 11.15 / 11.00 / 11.05 s (178 files, load 5.1) | 10.45 / 11.44 / 11.52 s (146 files, load 9.5) | — |
| **Build overhead vs direct** | **−0.9 %** | **+10.2 %** (Seatbelt-only +9.4 %) | ≤ 10 % |
| Development build rerun ([s04-build-rerun](run-20260926T171525Z/development/s04-build-rerun/manifest.json)) | — | 9.99 / 10.04 / 9.92 s (142 files): **−0.7 %** | ≤ 10 % |

The one build miss (+10.2 %) ran at load 9.5 and Seatbelt-only was slowed by the same
amount in that run, so it is attributed to host contention rather than the Supervisor;
the rerun on the same package is −0.7 %. Recorded per the inventory as a miss that needs
no tuning decision unless a quiet-host rerun reproduces it. The rerun's direct median is
9.99 s, marginally under the ≥ 10 s build target.

The build runs inside the same deny-default profile as every other case, plus read access
to the Xcode developer directory and the build script and read/write access to the
project; every build in both modes and the rerun produced the same program output. The supervised build's time
includes completion detection by the monitor (up to 0.1 s plus a scan).

Launch cost is dominated by `sandbox-exec` (~8 ms) and the helper's per-launch preflight
(a `sandbox-exec /usr/bin/true` profile compile, the scanner hash, and journal fsyncs).
A production helper can cache the compiled profile per policy digest and drop the
preflight spawn if tuning is ever needed; no budget requires it now.

## Findings

- **Cross-language MAC canonicalization.** `serde_json`'s default float parsing is not
  correctly rounded: about one in seven Python-written floats re-serialized differently,
  and a Python-signed journal failed verification in the native helper (S03
  `stale-boot`). With `arbitrary_precision` numbers keep their text and all cases pass.
  Production protocol/journal records should carry times as integers (ms or µs) rather
  than floats so the MAC never depends on float formatting.
- **Bundle sealing covers helpers.** Strict verification of the main executable fails
  when any nested helper changes, so a separate scanner signature check is only needed
  for replacement after start (covered by the SHA-256 pin).
- **Hardened runtime needs no entitlement** for this backend on macOS 26.5.2.
- **Path grants are checked for syntax only.** `read_paths`/`write_paths` must be
  absolute, bounded and free of `..`, but nothing stops a grant that covers the journal,
  key or control socket. Protected-path exclusion (spec §4) belongs to the #98 policy
  compiler and was not exercised through this helper.

## Host and signing matrix

| Mode | Status |
| --- | --- |
| macOS 26.5.2 arm64, ad-hoc | FIXTURE_PASS (local development only; ad-hoc code is not distributable) |
| macOS 26.5.2 arm64, Apple Development + hardened runtime | FIXTURE_PASS |
| Developer ID Application + notarization | HARNESS_LIMITED: no certificate or notary profile. Notarization's treatment of private SPI and `sandbox-exec` is unverified; no claim either way |
| Other macOS versions, Intel, macOS 27 | Not tested; unsupported until qualified |

## Supported APIs relied on

Public: `proc_listallpids`, `proc_pidinfo` (`PROC_PIDTBSDINFO`), `sysctl KERN_PROC_PID`,
`task_name_for_pid`, `task_info(TASK_AUDIT_TOKEN)`, `flock`, `setrlimit`,
`clock_gettime(CLOCK_MONOTONIC)`. Private or undocumented: `sandbox_check_by_audit_token`,
`sandbox_check` (by pid), `proc_pidinfo` flavor 17 `PROC_PIDUNIQIDENTIFIERINFO` (struct
declared locally), `proc_signal_with_audittoken` (in the SDK header, undocumented).
Deprecated: `sandbox-exec` / SBPL profiles. Apple can change any of these without notice.

## Release recommendation

The native primitive is the Seatbelt label (deny-default SBPL plus a per-execution
`mach-lookup` label), with a per-task Supervisor that adopts domains after owner loss
(#139 decision). It is technically viable on macOS 26 arm64 with large budget margins.
Before M1 is opened:

1. Qualify Developer ID + notarization with real credentials: rerun `qualify.py` with a
   Developer ID mode added to `package.py`, then notarize and staple the bundle.
2. Accept the private-SPI and deprecated-`sandbox-exec` risk explicitly (operator
   decision), with a runtime self-test that reports `sandbox_unavailable` if any API stops
   behaving as measured.
3. Accept the compatibility cost: App-Sandbox apps, self-sandboxing tools (SwiftPM,
   Bazel, Claude Code bash sandbox) and set-id tools cannot run inside a domain.
4. Carry into #98/#99/#105: integer timestamps in authenticated records, SIGTERM grace
   ≤ 2 s before the label stop, a recovery rule for tampered-journal domains, and the
   open #142 items (sleep/resume run, root-exits-with-descendants case).

## L01–L14 coverage for #92

M0 = bounded fixture evidence from S01–S04 on this host. Production E2E for every row
remains #107.

| Row | Requirement | M0 evidence | Status |
| --- | --- | --- | --- |
| L01 | Cancel a root with child/grandchild processes | S02 Gate 2 race/SIGCONT (×13 each, forking workloads), S03 triggers, S04 replays | PASS |
| L02 | `setsid`, group change, double-fork, reparent | S02 `steady` workload (setsid, detached writer, reparented to 1), Gate 1 spawn variants | PASS |
| L03 | Kill controller while descendants mutate | S03 `loss-controller` (native and Python helpers) | PASS |
| L04 | Kill Supervisor / server, separately and combined | S03 `loss-supervisor`, `loss-combined`, `loss-during-stop`; label backend has no further helper | PASS |
| L05 | Expiry, revocation, parent abort, kill switch | S03 `trigger-*`, `deadline-polling`, `deadline-while-down` | PASS |
| L06 | Root exits while descendants remain | Monitor records `exited` only when the label has no members; no dedicated case yet (#142 Q142-5) | PARTIAL |
| L07 | Repeated forks and concurrent launch vs stop | S02 fork races with 128 MiB parents; S03 idempotency (8+8 concurrent launches) | PASS |
| L08 | Ignore graceful signals, close FDs, flood output, stall controller | S03 `pressure-flood`, `channels-probe`, `ipc-malformed`; stop is forced (0 s grace), so graceful-signal handling is not exercised | PASS (forced stop) |
| L09 | Restart between intent, launch, ack, terminal persistence | S03 `crash-*` five points | PASS |
| L10 | Stale generation/handle, cross-task, reused PID | S03 `ipc-stale`, S02 stale audit-token and pid-reuse checks, sentinel in every case | PASS |
| L11 | Backend missing, setup/signing failure | S03 `helper-*`, S04 identity cases | PASS (ad-hoc/development); Developer ID HARNESS_LIMITED |
| L12 | Failure to confirm cleanup | S03 `cleanup-unconfirmed`, `helper-scanner-missing`, journal failure, `stale-boot` | PASS |
| L13 | Launch through another local service | S02 delegation (`launchctl`, allowed names), S01 delegation | PASS |
| L14 | H02 confinement and useful coding in packaged mode | S01 probe rerun on this host PASS; supervised clang build in the packaged helper; SwiftPM known incompatible | PARTIAL: S01 fixtures not driven through the packaged helper; Developer ID HARNESS_LIMITED |
| — | Sleep/resume | #142 C30 not yet run | OPEN |

#92 cannot pass on this evidence alone: L06 and L14 are partial, sleep/resume is open,
and the distribution mode is HARNESS_LIMITED.

## Replay

`python3 scripts/headless-lifetime/supervisor-native/qualify.py [--mode adhoc development]`
(about 35 minutes). Sections: `s04.py --package <package.json> --section identity launch
resources throughput build`.
