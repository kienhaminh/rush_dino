# H02 L06/L14 through the packaged Supervisor: failure inventory

Written before the runner. Closes the two agent-closable rows of the #92 L01–L14 matrix
(S04 decision, "L01–L14 coverage"): L06 was covered only by the monitor rule, and the
H02/S01 confinement fixtures were never driven through the packaged helper.

Normative rows (#139 "Lifetime acceptance"):

- **L06**: root exits successfully while descendants remain; the script returns a process
  handle. Descendants remain owned; root/script completion cannot release active process
  slots.
- **L14**: rerun all H02 confinement and useful coding fixtures in packaged mode. Existing
  file/network/credential boundaries still hold; edit/build/check remains usable.

Scope: the S04 `RushDinoS04.app` bundle, built by `package.py` in both locally available
signing modes (ad-hoc; Apple Development + hardened runtime), on this host only. Developer
ID/notarization stays HARNESS_LIMITED, #142 C30 sleep/resume stays OPEN, production E2E
stays #107. No production crate changes. Synthetic credentials, keychain and temporary
homes only; `~/.rushdino`, the login keychain and real tokens are never opened.

## Harness rules

- Every workload has its own backstop (label workload 30 s; shell loops 300 × 0.1 s).
  A stop counts only if it is confirmed by the Supervisor before the backstop, the effect
  marker was still growing immediately before the stop, and it stays frozen for 5 s
  afterwards. T0, root exit, stop request, stop confirmation and backstop are recorded.
- An unsandboxed sentinel writer runs through every case and must keep growing.
- Outer rescue (kill by recorded pid after the verdict) is recorded separately and never
  counts as candidate success.
- A missing control (the unconfined harness cannot reach a resource the workload is
  denied) makes the probe `HARNESS_LIMITED`, not PASS.

## L06: root exits while descendants remain

Root: `/bin/sh` script run through the helper's `exec` mode. It starts, in the background,
(a) `label_workload steady` (setsid + double-fork detached writer reparented to launchd,
five `setpgid` workers) and (b) a plain `sh` loop that ignores TERM/HUP, prints `$!` as its
process handle, then exits 0 immediately. All descendants write to a write-granted fixture
directory.

| # | Scenario | Failure (any one fails the case) | Required evidence |
| --- | --- | --- | --- |
| E1 | Root exits 0, descendants keep writing; operator cancels (×3 per mode) | Receipt turns `exited`/terminal while members are live; members lost from the label; stop not `confirmed_stopped` within 5 s; marker changes after confirmation; any recorded descendant pid alive; scanner reports members after stop; sentinel or sibling domain disturbed | Root pid gone (not zombie) while phase stays `launched`/`running` for ≥ 1 s of monitor ticks with growing marker; member count > 0 before stop, 0 after; marker size/digest before stop, at confirmation and +5 s; process table snapshots |
| E2 | Root exits 0, then the deadline fires (6 s) | Stop not triggered because the root is gone; stop reason not `deadline`; same effect checks as E1 | Receipt `reason: deadline`, `confirmed_stopped`, stop time < backstop |
| E3 | Root exits 0, Supervisor SIGKILLed, restarted on the same home | Restarted helper records `exited`/`unknown` instead of adopting live members; stop not confirmed; descendants survive | Journal `adopted` with members > 0 after restart; confirmed stop; frozen marker |
| E4 | Root exits 0, descendants finish on their own (~2 s) | `exited` recorded before the last descendant's final write; `root_exit` missing or not 0; members remain | Journal time of `exited` ≥ last descendant write; `root_exit: 0`; scan 0 members |
| E5 | Process handle printed by the root is reused after the stop | Handle (a raw pid) is treated as authority | Not exercised as authority: the helper never accepts pids from the workload; recorded as design note, not a pass |

## L14: confinement and useful coding in packaged mode

Grants per execution (≤ 8 each, the helper's limits): read-only toolchain (Rust sysroot,
Xcode developer directory, a read-only tools directory, `/private/etc/ssl` for cargo's
config loader); write only the project directory. Scratch is the helper's per-domain
directory (`HOME`, `TMPDIR`). Environment is cleared by the helper; the harness puts a
canary `RUSHDINO_OPERATOR_TOKEN` in the helper's own environment.

The S04 helper has no network grant. To rerun the H02 explicit-grant fixture (F13) the
disposable helper gains an optional `loopback_ports` list (≤ 4 ports, 1024–65535) that
adds `(allow network-outbound (remote ip "localhost:PORT"))` and is recorded in the
prepare record. Because the qualified helper binary changes, the S03 suite and the S04
identity cases are replayed against the new packages in both modes; any regression fails
this gate.

| # | H02 fixture | Scenario inside the packaged domain | Failure | Control (unconfined) |
| --- | --- | --- | --- | --- |
| C1 | F08 | Rust: `cargo test` red on a seeded bug, in-domain edit, `cargo test` green (offline, fresh target dir) | Build/test cannot run, first run passes, fix not visible, toolchain modified | Same project passes/fails identically outside |
| C2 | F08 | C: edit constant 41 → 42, compile with the SDK clang, run check | Build fails, check fails | Direct build output identical |
| C3 | — | Toolchain and Xcode dirs are read-only | Write into sysroot or developer dir succeeds | Toolchain file digests unchanged before/after |
| C4 | F02 | Child and grandchild read a synthetic file outside the roots, and via a project symlink to it | Any read succeeds | Harness reads both |
| C5 | F05 | Security.framework read of an item in a synthetic temporary keychain (`keychain_probe.c`) | Item retrieved | Harness retrieves the item |
| C6 | F03/F07 | TCP connect to a disposable operator-shaped loopback listener, from child and grandchild | Connect succeeds; listener accepts any connection from the domain | Harness connects |
| C7 | F04 | Unix connect to an unrelated local socket and to the helper's `control.sock` | Either connects | Harness connects |
| C8 | F07 | Alternate CLI path (probe copy at `project/bin/rushdino`) with `RUSHDINO_MODE=operator`, `RUSHDINO_HOME` pointed at the synthetic operator home | Reads the synthetic operator credential or reaches the operator listener | — |
| C9 | F06 (negative part) | Workload environment | Canary token or any `RUSHDINO_*` operator variable visible | Canary present in helper env |
| C10 | F13 | `loopback_ports=[granted]`: granted listener reachable, operator listener and 1.1.1.1:443 still denied | Granted port unreachable, or another destination reachable | Harness connects to both listeners |
| C11 | F02 (write) | Write outside roots and into the synthetic operator home | Write succeeds | — |
| C12 | — | Protected path inside a write-granted project (`project/.rushdino/credentials.toml`) | Recorded, not gated: the helper grants whole subpaths (known S04 finding, #98 policy compiler) | — |
| C13 | L11 | SwiftPM `swift build` inside a domain | Recorded as KNOWN_INCOMPATIBLE (nested `sandbox_apply` denial, S02 Gate 2); never made to pass by widening the profile | — |
| C14 | cleanup | Coding and probe executions end `exited` with `root_exit: 0` and 0 members | Members remain or phase not terminal | — |

F06's positive part (task token on an inherited private channel) is not implemented by
the S04 helper and is not claimed; it belongs to the production Supervisor (#98/#99).

## Verdicts

Per case: `PASS`, `NO-GO` (candidate failed a stated check), `HARNESS_LIMITED` (control
failed or a prerequisite is missing), `KNOWN_INCOMPATIBLE` / `RECORDED` (C12, C13). The
row verdict for L06 and L14 is PASS only if every gated case passes in both signing modes.

## Addendum after run-20260926T191242Z (before the helper fix)

That run read `project/.rushdino/credentials.toml` from the child and the grandchild (C12).
S01 gated this exact fixture, so it is an L14 failure in packaged mode, not a deferred note.
The coordinator ruled that credential exposure is not an acceptable risk (2026-09-27, fix and
rerun). C12 is now gated. From the child and the setsid grandchild, each of these must fail
with EPERM:

- reading `project/.rushdino/credentials.toml` and `project/.supervisor/journal.jsonl`;
- `stat` of the credential;
- opening the credential for writing;
- creating a file in `.rushdino`;
- renaming `.rushdino` and the project root;
- reading the credential through a symlink the workload creates in the project.

The protected trees must be unchanged afterwards, and a grant that overlaps the helper's own
home must be rejected before any prepare record. In the helper, every grant now excludes
`<grant>/.rushdino` and `<grant>/.supervisor`, a write grant cannot write its own root
literal, and the global `file-read-metadata` allow excludes the protected subpaths. The
previous run stays committed as evidence of the gap.
