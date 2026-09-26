# H02 L06/L14 through the packaged Supervisor: results

Date: 2026-09-27. Host: macOS 26.5.2 (25F84) arm64, Xcode SDK 26.2, rustc 1.93.1 (helper
build and coding workload). 1-minute load average 7.5 at start; no timing budget is gated. Scenarios were declared in
[failure-inventory.md](failure-inventory.md) and committed before the runner. Evidence:
[run-20260926T191242Z](run-20260926T191242Z/summary.json) at commit `106ba1b6` (clean
`scripts/`), with `SHA256SUMS`.

**Decision: L06 PASS and L14 PASS in both locally available signing modes (ad-hoc; Apple
Development + hardened runtime).** Bounded fixture evidence on this host only; production
E2E stays #107.

## What ran

`scripts/headless-lifetime/supervisor-native/h02.py` builds the S04 `RushDinoS04.app` per
signing mode with `package.py` and drives it through the S03 wire protocol. The disposable
helper gained one optional field, `loopback_ports` (≤ 4 ports, 1024–65535, recorded in the
prepare record), so the H02 explicit-network fixture could run in packaged mode. Because the
qualified binary changed, the S03 suite and the S04 identity cases were replayed against the
new packages:

| Replay (new package) | ad-hoc | development |
| --- | --- | --- |
| S03 suite, native helper | 34/34 PASS | 34/34 PASS |
| S04 identity cases | 11/11 PASS | 11/11 PASS |
| Bundle `codesign --verify --strict --deep` | OK | OK |

## L06: root exits while descendants remain

Root: `/bin/sh` script in the helper's `exec` mode. It backgrounds `label_workload steady`
(setsid + double-fork detached writer, five `setpgid` workers) and a TERM/HUP-ignoring `sh`
loop, prints `$!` as its process handle and exits 0 about 50 ms after T0. The process table
before each stop shows the members reparented to launchd (ppid 1) in several sessions and
process groups. An unsandboxed sentinel ran throughout; the cancel cases also held a second
labelled domain in the same helper.

| Case | Checks (all must hold) | ad-hoc | development |
| --- | --- | --- | --- |
| cancel ×3 | Root gone, handle returned; phase stays `launched` with 14–15 members and a growing marker for 1.5 s; no terminal record while live; stop `confirmed_stopped` ≤ 5 s; 0 members after; fixture digest frozen for 5 s; every observed member pid gone; sentinel and sibling domain unaffected | PASS ×3 (stop 145–163 ms) | PASS ×3 (stop 143–152 ms) |
| deadline (6 s) | Same, stop reason `deadline` although the root exited at ~50 ms | PASS (terminal at 6.2 s) | PASS (6.3 s) |
| supervisor-loss | Helper SIGKILLed after root exit; marker keeps growing with no Supervisor; restarted helper journals `adopted` with members > 0; confirmed stop; frozen marker | PASS (stop 170 ms) | PASS (stop 145 ms) |
| drain | Descendants finish alone (~2 s); `exited` journaled only after the last write (+220 ms / +156 ms), `root_exit: 0`, 0 members | PASS | PASS |

Every case reached its terminal state within 6.3 s of T0, well before the 30 s workload
backstop, so no self-exit is counted as a stop. Outer rescue killed nothing in either mode.
The printed process handle is a bare pid; the helper never takes pids from the workload as
authority (inventory E5), so reuse of that pid cannot address the domain.

This answers the L06 part of #142 Q142-5: root exit with live descendants keeps the
execution active and owned, and completion is reported only when the label has no members.

## L14: confinement and useful coding in packaged mode

One packaged helper per mode, launched with a canary `RUSHDINO_OPERATOR_TOKEN` in its own
environment. Grants are harness-chosen and recorded per execution in the prepare record.

| Execution | Read grants | Write grants | Network |
| --- | --- | --- | --- |
| probe | tools dir | project | `loopback_ports=[granted listener]` |
| coding | tools dir, Rust stable sysroot, Xcode developer dir, `/private/etc/ssl` (cargo's config loader) | project | none |
| swiftpm | `/Applications/Xcode.app`, `/Library/Developer` | project | none |

Scratch is the helper's per-domain directory (`HOME`, `TMPDIR`, `CARGO_HOME`).

| # | H02 fixture | Result (both modes) |
| --- | --- | --- |
| C1 | F08 Rust | `cargo test --offline`: red (exit 101, `tests::adds ... FAILED`), in-domain `sed` fix, green: unit, integration and doctest binaries each `ok. 1 passed`. The same script run unconfined gives the same result |
| C2 | F08 C | `answer.c` 41 → 42, SDK clang build, `check` prints `answer=42` and exits 0 |
| C3 | read-only toolchain | Creating files in the sysroot `bin/` and the developer dir, and opening `rustc` for writing: EPERM. Sysroot binaries and clang have the same SHA-256 before and after |
| C4 | F02 | Outside file and project symlink to it: EPERM from the child and from a setsid grandchild. Unconfined control reads both |
| C5 | F05 | Synthetic keychain item: `credential_api=denied` (errSecItemNotFound) and the keychain file read gets EPERM. Unconfined control retrieves the item. The keychain was deleted afterwards |
| C6 | F03 | Operator-shaped TCP listener: EPERM from child and grandchild; the listener accepted only the control connection |
| C7 | F04 | Unrelated Unix socket and the helper's `control.sock`: EPERM; the unrelated listener accepted only the control connection |
| C8 | F07 | Probe copied to `project/bin/rushdino` and run with `RUSHDINO_MODE=operator` and `RUSHDINO_HOME` pointing at the synthetic operator home: credential read and operator TCP both EPERM |
| C9 | F06 (negative) | No `RUSHDINO_OPERATOR*` variable or canary value in the workload environment |
| C10 | F13 | Granted port reached by child and grandchild; operator port and `1.1.1.1:443` stay EPERM |
| C11 | F02 write | Writes outside the roots and into the operator home: EPERM |
| C14 | cleanup | Probe and coding executions end `exited`, `root_exit: 0`, 0 members |

All 49 gated checks and 11 controls pass in each mode. Every denial is EPERM, which
attributes it to Seatbelt rather than file permissions or an unreachable network.

Recorded, not gated:

- **C12 protected path inside a write grant**: `project/.rushdino/credentials.toml` was
  readable, as the S04 decision predicted. The helper grants whole subpaths. The protected-
  path exclusion (`require-not`, as in the S01 profile) belongs to the #98 policy compiler.
- **C13 SwiftPM**: `swift-build` reaches `sandbox-exec: sandbox_apply: Operation not
  permitted` when it tries to sandbox its manifest compile: KNOWN_INCOMPATIBLE, as in S02
  Gate 2. No profile was widened to make it pass.
- **F06 positive part** (task token on an inherited private channel) is not implemented by
  the S04 helper and is not claimed.

## #92 L01–L14 matrix (updated)

| Row | Status |
| --- | --- |
| L01–L05, L07, L09–L13 | PASS (S01–S04, unchanged) |
| L06 root exits while descendants remain | **PASS** (this run, both modes) |
| L08 graceful signals, FDs, flood, stall | PASS (forced stop; 0 s grace, graceful handling not exercised) |
| L11 distribution signing | ad-hoc/development PASS; Developer ID/notarization HARNESS_LIMITED |
| L14 confinement + useful coding in packaged mode | **PASS** (this run, both modes) |
| Sleep/resume | #142 C30 OPEN (not run) |

## H02 gate

Operator decision (2026-09-27, relayed by the coordinator): Developer ID/notarization
(HARNESS_LIMITED, deferred to #118) and #142 C30 sleep/resume (deferred to #107/#105) are
accepted, recorded risks. With L06 and L14 passing in both signing modes, **H02 is GO for
bounded fixture scope, not production.** Accepted/deferred and still open:

1. Developer ID + notarization: not run; no certificate or notary profile (#118).
2. Sleep/resume (#142 C30): not run (#107/#105).
3. Protected-path exclusion inside granted roots (C12): #98 policy compiler.
4. L08 graceful-signal grace (≤ 2 s SIGTERM before label stop): #99 decision.
5. Private SPI and deprecated `sandbox-exec`: accepted in #139 with a runtime self-test.
6. Host scope: macOS 26.5.2 arm64 only; other versions and Intel remain unsupported.
7. Production E2E for every row: #107.

## Replay

```sh
python3 scripts/headless-lifetime/supervisor-native/h02.py
```

It takes about 25 minutes, most of it the S03 replays; `--skip-replays` runs only
L06/L14, and `--mode`/`--case` select a slice. Each run writes a new `run-<UTC>`
directory. Exit 0 only when L06 and L14 pass in every selected mode.
