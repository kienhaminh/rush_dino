# S04 packaged Supervisor: results

Date: 2026-09-26/27. Host: macOS 26.5.2 (25F84), arm64 (Apple silicon, 8 cores), Xcode
SDK 26.2, rustc 1.93.1, Apple clang 17.0.0. Scenarios and budgets were declared in
[failure-inventory.md](failure-inventory.md) before the code. Evidence:
[run-20260926T184843Z](run-20260926T184843Z/summary.json) at commit `20f4d899` (clean
`scripts/`), 12 MiB, 2,416 checksummed files. That run measured the helper before L14; the
current helper is merge `1c787983` (this branch plus #226), requalified in
[run-20260927T030101Z](run-20260927T030101Z/summary.json) (see L14 below).

**Decision: FIXTURE_PASS for ad-hoc and Apple Development + hardened runtime on this
host. The distribution mode is ad-hoc signed, not notarized (operator decision,
2026-09-27: free public release without a Developer ID).** All review budgets are met,
launch and memory with wide margins; build overhead is within host noise. Recommendation below.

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
native helper **36/36 PASS** (including the two L06 root-exit cases; in development mode two
trigger cases first failed in harness setup under load, `controls-other` not ready in 5 s,
and passed on a same-package [rerun](run-20260926T184843Z/development/s03-rerun/manifest.json)); S02 Gate 2 with the bundled scanner **14/14 FIXTURE_PASS**
(race and child-SIGCONT ×3 each, noise with live set-id `top`, adoption, delegation,
extension, SwiftPM); identity cases **11/11 PASS**; outer cleanup confirmed.

| Identity case | Inventory | Result (both modes) |
| --- | --- | --- |
| verified-helper | P1, P8 | Strict verification, cdhash and protocol OK (verify 20 ms ad-hoc, 29 ms development); launch with grants + confirmed stop; the prepare record's `profile_sha256` matches the profile file and lists the granted read/write paths |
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

Host load: the operator paused a local VM, but another workspace's integration tests were
running, so the 1-minute load average was 3.3–7.8 in the measurement sections (15-minute
average up to 23) and 15–29 during the builds. The runner waited up to 10 minutes for a
load below 4. Launch and memory margins are far larger than this noise; the build
comparison is noisy (Seatbelt-only ranged from −6.0 % to +13.7 %).

| Metric | ad-hoc | development (hardened) | Budget |
| --- | --- | --- | --- |
| Warm launch to first workload effect, p50 / p95: direct | 4.2 / 7.2 ms | 2.9 / 3.8 ms | — |
| Seatbelt only | 13.2 / 16.0 ms | 10.9 / 11.9 ms | — |
| Seatbelt + Supervisor (warm helper) | 31.9 / 43.0 ms | 27.5 / 30.2 ms | — |
| **Added p95 vs direct** | **35.7 ms** | **26.4 ms** | ≤ 100 ms |
| Fresh helper (verify + spawn + hello + launch), p50 / p95 | 71.0 / 83.0 ms | 70.2 / 74.0 ms | — |
| of which verify + start, p50 | 39.5 ms | 45.6 ms | — |
| Two concurrent tasks, launch p50 / p95 | 38.5 / 88.3 ms | 31.6 / 59.4 ms | — |
| Stop to confirmed, one task p50 / p95 | 132 / 144 ms | 140 / 149 ms | ≤ 5 s |
| Stop, two concurrent tasks p50 / p95 | 144 / 167 ms | 156 / 180 ms | ≤ 5 s |
| **Helper idle RSS** | **1.5 MiB** | **1.5 MiB** | ≤ 30 MiB |
| Helper busy RSS max / CPU (2 executions, observe loop) | 2.6 MiB / 1.2 % | 2.7 MiB / 1.2 % | — |
| 64 MiB stdout: direct / Seatbelt / Supervisor | 743 / 446 / 462 MiB/s | 1373 / 797 / 710 MiB/s | — |
| Offline clang build, median of 3: direct / Seatbelt / Supervisor | 13.74 / 12.91 / 14.61 s (146 files) | 12.87 / 14.63 / 13.76 s (178 files) | — |
| **Build overhead vs direct** | **+6.4 %** (Seatbelt-only −6.0 %) | **+6.9 %** (Seatbelt-only +13.7 %) | ≤ 10 % |

An earlier full run on a quieter host (1-minute load 3.8–6.2; superseded because the helper
changed for L06) measured added p95 26.8/28.2 ms, idle RSS 1.8/1.9 MiB and build overhead
−0.9 % / −0.7 %, consistent with these results.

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
- **Path grants were checked for syntax only.** Before L14 nothing stopped a grant that
  covered the journal, key or control socket, and protected paths inside a granted
  project stayed readable. The L14 change below closes both in the helper; the production
  policy compiler (#98) must carry the same rules.
- **Protected paths must be canonical.** Seatbelt matches resolved paths, and the helper
  quotes `protected_paths` as given. With a write grant on `/private/tmp/…/project`, a
  protected path spelled `/tmp/…/project/.rushdino` excluded nothing and the credential
  file was read; the canonical spelling was denied
  ([probe](l14/canonical-path/result.json)). Non-canonical write grants fail closed, but
  protected paths failed open. Fixed in `53eb3e7e`: the helper rejects any grant or
  protected path whose existing prefix is not canonical or that has empty, `.` or `..`
  components; the S01 fail-closed row now covers both spellings. #98 must keep this rule.

## Host and signing matrix

| Mode | Status |
| --- | --- |
| macOS 26.5.2 arm64, ad-hoc | FIXTURE_PASS; distribution mode |
| macOS 26.5.2 arm64, Apple Development + hardened runtime | FIXTURE_PASS |
| Developer ID Application + notarization | Not used for distribution; not tested |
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

1. Ship ad-hoc signed without notarization. Downloaded copies are quarantined, so the
   operator allows the app once in System Settings › Privacy & Security (or clears
   `com.apple.quarantine`), and each release has a new cdhash, so TCC grants may be
   asked for again after an update.
2. Accept the private-SPI and deprecated-`sandbox-exec` risk explicitly (operator
   decision), with a runtime self-test that reports `sandbox_unavailable` if any API stops
   behaving as measured.
3. Accept the compatibility cost: App-Sandbox apps, self-sandboxing tools (SwiftPM,
   Bazel, Claude Code bash sandbox) and set-id tools cannot run inside a domain.
4. Carry into #98/#99/#105: integer timestamps in authenticated records, SIGTERM grace
   ≤ 2 s before the label stop, a recovery rule for tampered-journal domains, and the
   open #142 sleep/resume run.

## L14: S01 through the packaged helper

Inventory: [l14-failure-inventory.md](l14-failure-inventory.md). `s01_probe.py --package`
runs the eight S01 cases with the packaged helper as the only launcher; the worker's
checks are unchanged.

- **Baseline** ([l14/baseline-adhoc](l14/baseline-adhoc/20260927T015405201695Z/summary.md)),
  helper built from `dev` before the change (without the L06 commits; see its source
  hashes): **NO-GO**. Every launch was rejected (`args` ≤ 8, paths ≤ 8),
  and a read grant inside the helper home was accepted and launched.
- **Helper change:** profiles are compiled from typed `start` fields: protected-path
  exclusions on every grant plus rename protection for their ancestors, metadata only for
  ancestors of granted roots (no global `file-read-metadata`), at most one
  `loopback-port` grant (`network-outbound` to `localhost:PORT`), a bounded `env` map. The
  helper rejects grants that overlap its home, marks inherited descriptors close-on-exec
  at startup, and places a task socket passed with `SCM_RIGHTS` at fd 3.
- **Result** ([run-20260927T015909Z](run-20260927T015909Z/summary.json), commit
  `fc791e0a`): S01 packaged **8/8 PASS** in ad-hoc and development. The worker passes
  31/31 root and 27/27 child checks with exactly the allowlisted environment and fd 3 as
  the only extra descriptor, although the helper itself was started with the hostile
  environment and three injected descriptors. Unsupported grants are rejected with
  `invalid-grant`. Grants over or inside the helper home are rejected. The worker's control-socket probe targets the fixture
  listener inside the protected `.supervisor` tree; the helper's own `control.sock` is
  outside every grant and was not probed directly.
- **Requalification** of the changed helper, same run, per mode (ad-hoc / development):
  S03 **36/36**, Gate 2 **14/14 FIXTURE_PASS**, identity **11/11**, outer cleanup confirmed.
  Added warm p95 46.6 / 28.4 ms (≤ 100 ms), idle RSS 1.7 / 1.9 MiB (≤ 30 MiB), build
  overhead +2.2 % / −2.9 % (≤ 10 %), stop p95 176 / 134 ms. Load average was 4–8.
- **Merge with #226** (`1c787983`). #226 qualified L06/L14 through the same helper with
  `h02.py`. The merged helper keeps the typed fields above and adds #226's
  `loopback_ports` and automatic `<grant>/.rushdino`/`<grant>/.supervisor` exclusion.
  Requalified in [run-20260927T030101Z](run-20260927T030101Z/summary.json) and
  [h02/run-20260927T034252Z](../h02/run-20260927T034252Z/summary.json):
  - Both modes: S01 packaged **PASS** (now including the non-canonical rows), Gate 2
    **14/14**, identity **11/11**, `h02.py` L06 **6/6** and L14 **PASS**, cleanup confirmed.
  - S03: ad-hoc **36/36**. Development 35/36 in qualify and 34/36 in the `h02.py` replay.
    The three non-PASS cases were `HARNESS_LIMITED` at fixture setup
    (`fixture not ready: controls-other`). All three passed when rerun on the same package
    (same cdhash) ([s03-rerun](run-20260927T030101Z/development/s03-rerun/manifest.json)).
  - Ad-hoc (the distribution mode) budgets: added warm p95 34.1 ms, idle RSS 1.6 MiB,
    build +6.2 %, stop p95 163 ms, at load 7–10.
  - Development ran at load 25–39 with other sessions active. Seatbelt-only p95 alone was
    46 ms against 12 ms direct, so the development timings (added p95 241 ms, build
    +24.7 %) measure the host, not the helper, and are not a qualification. The
    development budget row stands on the pre-merge run above.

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
| L06 | Root exits while descendants remain | S03 `root-exit-descendants` (root exits 0, `setsid` child keeps running: execution stays active, root exit journaled separately, stop confirms) and `root-exit-child-finishes` (`exited` once the label is empty); Python and native helpers | PASS |
| L07 | Repeated forks and concurrent launch vs stop | S02 fork races with 128 MiB parents; S03 idempotency (8+8 concurrent launches) | PASS |
| L08 | Ignore graceful signals, close FDs, flood output, stall controller | S03 `pressure-flood`, `channels-probe`, `ipc-malformed`; stop is forced (0 s grace), so graceful-signal handling is not exercised | PASS (forced stop) |
| L09 | Restart between intent, launch, ack, terminal persistence | S03 `crash-*` five points | PASS |
| L10 | Stale generation/handle, cross-task, reused PID | S03 `ipc-stale`, S02 stale audit-token and pid-reuse checks, sentinel in every case | PASS |
| L11 | Backend missing, setup/signing failure | S03 `helper-*`, S04 identity cases | PASS |
| L12 | Failure to confirm cleanup | S03 `cleanup-unconfirmed`, `helper-scanner-missing`, journal failure, `stale-boot` | PASS |
| L13 | Launch through another local service | S02 delegation (`launchctl`, allowed names), S01 delegation | PASS |
| L14 | H02 confinement and useful coding in packaged mode | All eight S01 cases launched only through the packaged helper, ad-hoc and development (above); supervised clang build; SwiftPM known incompatible | PASS |
| — | Sleep/resume | #142 C30 not yet run | OPEN |

#92 cannot pass on this evidence alone: sleep/resume is open.

## Replay

`python3 scripts/headless-lifetime/supervisor-native/qualify.py [--mode adhoc development]`
(about 35 minutes). Sections: `s04.py --package <package.json> --section identity launch
resources throughput build`.
