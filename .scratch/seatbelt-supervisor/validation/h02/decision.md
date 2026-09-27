# H02 L06/L14 through the packaged Supervisor: results

Date: 2026-09-27. Host: macOS 26.5.2 (25F84) arm64, Xcode SDK 26.2, rustc 1.93.1 (helper
build and coding workload). Load average was 6.2 at the start; no timing budget is gated.
Scenarios were declared in [failure-inventory.md](failure-inventory.md) and committed before
the runner.

Evidence:

- [run-20260926T193306Z](run-20260926T193306Z/summary.json), the qualifying run, at commit
  `b0a5dc3c` (clean `scripts/`).
- [run-20260926T191242Z](run-20260926T191242Z/summary.json), the earlier run at `106ba1b6`,
  which exposed the protected-path gap below.

Both have `SHA256SUMS`.

**Decision: L06 PASS and L14 PASS in both locally available signing modes (ad-hoc; Apple
Development + hardened runtime).** This is bounded fixture evidence on this host only;
production E2E stays with #107.

## Protected-path gap found and fixed

In the first run, the packaged helper granted whole subpaths. The child and the setsid
grandchild could read `project/.rushdino/credentials.toml` inside the write-granted project.
S01 gates this case, so it failed L14 in packaged mode. On 2026-09-27 the coordinator,
answering the C12 escalation, ruled that credential exposure is not an acceptable risk:
fix it and rerun.

The disposable helper now:

- excludes `<grant>/.rushdino` and `<grant>/.supervisor` from every read and write grant;
- denies writes to the literal grant root, so the project cannot be renamed away;
- restricts its global `file-read-metadata` allow to exclude the protected subpaths (an
  unfiltered allow is not overridden by a later deny);
- rejects a grant that overlaps its own home (journal, key, control socket) before any
  prepare record.

C12 is gated in the qualifying run. The first run stays committed as evidence of the gap.

## What ran

`scripts/headless-lifetime/supervisor-native/h02.py` builds the S04 `RushDinoS04.app` per
signing mode with `package.py` and drives it through the S03 wire protocol. The helper also
gained an optional `loopback_ports` grant (≤ 4 ports, 1024–65535, recorded in the prepare
record) for the H02 explicit-network fixture. The qualified binary changed, so the S03
suite and the S04 identity cases were replayed against the new packages:

| Replay (new package) | ad-hoc | development |
| --- | --- | --- |
| S03 suite, native helper | 34/34 PASS | 34/34 PASS |
| S04 identity cases | 11/11 PASS | 11/11 PASS |
| Bundle `codesign --verify --strict --deep` | OK | OK |

## L06: root exits while descendants remain

The root is a `/bin/sh` script in the helper's `exec` mode. It:

- backgrounds `label_workload steady` (setsid + double-fork detached writer, five `setpgid`
  workers);
- backgrounds a `sh` loop that ignores TERM/HUP;
- prints `$!` as its process handle and exits 0 about 50 ms after T0.

The process table before each stop shows the members reparented to launchd (ppid 1),
spread across several sessions and process groups. An unsandboxed sentinel ran throughout.
The cancel cases also held a second labelled domain in the same helper.

| Case | Checks (all must hold) | ad-hoc | development |
| --- | --- | --- | --- |
| cancel ×3 | Root gone and handle returned. For 1.5 s the phase stays `launched` with 15 members and a growing marker. No terminal record while live. Stop `confirmed_stopped` within 5 s. Afterwards: 0 members, fixture digest frozen for 5 s, every observed member pid gone, sentinel and sibling domain unaffected | PASS ×3 (stop 132–156 ms) | PASS ×3 (stop 137–166 ms) |
| deadline (6 s) | Same checks; stop reason `deadline` although the root exited at ~50 ms | PASS (terminal at 6.2 s) | PASS (6.3 s) |
| supervisor-loss | Helper SIGKILLed after root exit. The marker keeps growing with no Supervisor. The restarted helper journals `adopted` with members > 0, then a confirmed stop and a frozen marker | PASS (stop 146 ms) | PASS (stop 147 ms) |
| drain | Descendants finish on their own (~2 s). `exited` is journaled only after the last write (+81 ms / +108 ms), with `root_exit: 0` and 0 members | PASS | PASS |

Every case reached its terminal state within 6.3 s of T0, well before the 30 s workload
backstop, so no self-exit counts as a stop. Outer rescue killed nothing in either mode.

The printed process handle is a bare pid. The helper never accepts pids from the workload
as authority (inventory E5), so reuse of that pid cannot address the domain.

This answers the L06 part of #142 Q142-5. When the root exits with live descendants, the
execution stays active and owned. Completion is reported only when the label has no
members.

## L14: confinement and useful coding in packaged mode

Each mode used one packaged helper, launched with a canary `RUSHDINO_OPERATOR_TOKEN` in its
own environment. The harness chose the grants; each execution's grants are recorded in its
prepare record.

| Execution | Read grants | Write grants | Network |
| --- | --- | --- | --- |
| probe | tools dir | project | `loopback_ports=[granted listener]` |
| coding | tools dir, Rust stable sysroot, Xcode developer dir, `/private/etc/ssl` (cargo's config loader) | project | none |
| swiftpm | `/Applications/Xcode.app`, `/Library/Developer` | project | none |

Scratch space is the helper's per-domain directory (`HOME`, `TMPDIR`, `CARGO_HOME`).

| # | H02/S01 fixture | Result (both modes) |
| --- | --- | --- |
| C1 | F08 Rust | `cargo test --offline` fails first (exit 101, `tests::adds ... FAILED`). After an in-domain `sed` fix it passes: unit, integration and doctest binaries each report `ok. 1 passed`. The same script run unconfined gives the same result |
| C2 | F08 C | `answer.c` changed 41 → 42, built with the SDK clang; `check` prints `answer=42` and exits 0 |
| C3 | read-only toolchain | Creating files in the sysroot `bin/` or the developer dir, and opening `rustc` for writing: EPERM. Sysroot binaries and clang hash the same before and after |
| C4 | F02 | The outside file, and a project symlink to it: EPERM from the child and from a setsid grandchild. The unconfined control reads both |
| C5 | F05 | Synthetic keychain item: `credential_api=denied` (errSecItemNotFound). Reading the keychain file: EPERM. The unconfined control retrieves the item; the keychain was deleted afterwards |
| C6 | F03 | Operator-shaped TCP listener: EPERM from the child and the grandchild. The listener accepted only the control connection |
| C7 | F04 | An unrelated Unix socket and the helper's `control.sock`: EPERM. The unrelated listener accepted only the control connection |
| C8 | F07 | The probe, copied to `project/bin/rushdino` and run with `RUSHDINO_MODE=operator` and `RUSHDINO_HOME` set to the synthetic operator home: credential read and operator TCP both EPERM |
| C9 | F06 (negative part) | The workload environment contains no `RUSHDINO_OPERATOR*` variable and no canary value |
| C10 | F13 | The child and the grandchild reach the granted port; the operator port and `1.1.1.1:443` stay EPERM |
| C11 | F02 write | Writes outside the roots and into the operator home: EPERM |
| C12 | S01 protected paths | EPERM from the child and the grandchild for each of: reading `project/.rushdino/credentials.toml` and `project/.supervisor/journal.jsonl`, `stat`, open-for-write, create in `.rushdino`, renaming `.rushdino` and the project root, and reading through a workload-created symlink. Protected trees unchanged. A grant over the helper home is rejected (`protected-grant`) with no prepare record. The unconfined control reads and stats both files |
| C14 | cleanup | Probe and coding executions end `exited` with `root_exit: 0` and 0 members |

All 67 gated checks and 14 controls pass in each mode. Every denial is EPERM, which
attributes it to Seatbelt rather than to file permissions or an unreachable network.

Recorded but not gated:

- **C13 SwiftPM**: `swift-build` fails with `sandbox-exec: sandbox_apply: Operation not
  permitted` when it tries to sandbox its manifest compile. This is KNOWN_INCOMPATIBLE, as
  in S02 Gate 2; no profile was widened to make it pass.
- **F06 positive part** (task token on an inherited private channel): the S04 helper does
  not implement it, and it is not claimed.
- **S01 relocation-anchor variant**: protection covers only `.rushdino`/`.supervisor`
  directly under each grant root. Nested protected locations are not modelled; that belongs
  to the #98 policy compiler.

## #92 L01–L14 matrix (updated)

| Row | Status |
| --- | --- |
| L01–L05, L07, L09–L13 | PASS (S01–S04, unchanged) |
| L06 root exits while descendants remain | **PASS** (this run, both modes) |
| L08 graceful signals, FDs, flood, stall | PASS (forced stop only; 0 s grace, graceful handling not exercised) |
| L11 distribution signing | ad-hoc/development PASS; Developer ID/notarization HARNESS_LIMITED |
| L14 confinement + useful coding in packaged mode | **PASS** (this run, both modes, with the protected-path fix) |
| Sleep/resume | #142 C30 OPEN (not run) |

## H02 gate

The operator decided on 2026-09-27, relayed by the coordinator (`msg_2ce21cd09795`), to
accept two recorded risks: Developer ID/notarization (HARNESS_LIMITED, deferred to #118)
and #142 C30 sleep/resume (deferred to #107/#105). L06 and L14 pass in both signing modes,
so **H02 is GO for bounded fixture scope, not production.**

Accepted and deferred:

1. Developer ID + notarization: not run; there is no certificate or notary profile (#118).
2. Sleep/resume (#142 C30): not run (#107/#105).

Still open, not accepted as risks:

3. Nested protected locations and the production policy compiler (#98).
4. L08 graceful-signal grace (≤ 2 s SIGTERM before the label stop): a #99 decision.
5. SwiftPM and other self-sandboxing tools cannot run inside a domain.
6. Private SPI and deprecated `sandbox-exec`: accepted in #139, with a runtime self-test.
7. Host scope: macOS 26.5.2 arm64 only; other versions and Intel stay unsupported.
8. Production E2E for every row: #107.

## Replay

```sh
python3 scripts/headless-lifetime/supervisor-native/h02.py
```

A full run takes about 20 minutes, most of it the S03 replays. `--skip-replays` runs only
L06/L14, and `--mode`/`--case` select a slice. Each run writes a new `run-<UTC>` directory
and exits 0 only when L06 and L14 pass in every selected mode.
