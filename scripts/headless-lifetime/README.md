# macOS process lifetime discrimination probe

This bounded H02 follow-up tests whether launchd process-group cleanup and denying
`setsid`/`setpgid` syscall entry establish the required ownership boundary. It does
not register a production backend or qualify the full lifetime specification.

```sh
python3 scripts/headless-lifetime/probe.py
```

Run on macOS in an environment permitted to execute `sandbox-exec` and bootstrap
per-user launchd jobs. An outer tooling sandbox may require an authorized escalation.
No root access, persistent LaunchAgents installation, real RushDino runtime home or
operator credential is used. Only uniquely named `org.rushdino.validation.lifetime.*`
jobs created by this invocation are removed.

The runner compiles and ad-hoc signs its C fixture. It compares direct group/session
changes with `posix_spawn` attributes, then kills the root of five disposable jobs.
Children ignore SIGTERM and mutate a synthetic marker. Each has an independent
30-second backstop. Measurement uses a 5-second shutdown bound and 5-second observation;
fixture backstop and outer rescue cleanup never count as candidate success.

Recorded self audit tokens target fixture signals by PID and generation. An invalid
generation must return ESRCH while the live marker continues. This probes an identity
primitive only: fixture-provided identities are not a general trusted descendant
registry, and libproc's exported declarations do not imply a stable public API.

Evidence is written to `.scratch/headless-command-interface/validation/lifetime/evidence/`.
It includes source and binary hashes, exact commands, profiles/job definitions,
identities, effects, cleanup and checksums. `--output PATH` selects a new evidence
directory. Do not overwrite an earlier run.

The probe returns 1 for NO-GO, HARNESS_LIMITED, INTERRUPTED or incomplete qualification; inspect
`manifest.json` for the distinction. A `FIXTURE_PASS` only describes that case.
If cleanup cannot be confirmed, the temporary directory is retained and named in the
manifest. Original H02 evidence remains unchanged.

Real operator-interruption regression (sends SIGINT after first fixture readiness):

```sh
python3 scripts/headless-lifetime/check_interrupt.py --phase ready
python3 scripts/headless-lifetime/check_interrupt.py --phase cleanup
```

The check returns 0 only when no later case starts and cleanup is confirmed. It
retains the probe manifest and `interruption-check.json` with its own source hash.

## Seatbelt-label candidate

`label/` probes the #141 Seatbelt-label candidate: a unique `mach-lookup` rule in the
deny-default profile marks every process of one execution, and `label_scan` classifies
processes through `sandbox_check_by_audit_token` (private SPI). Gate 1 checks whether a
member can lose the label:

```sh
python3 scripts/headless-lifetime/label/gate1.py
```

Evidence goes to `.scratch/seatbelt-supervisor/validation/s02/label/`. See
`failure-inventory.md` and `decision.md` there. The gate starts no fork loops, samples for
3 seconds per case and kills every tracked process afterwards; rescue kills never count
as a pass.

Gate 2 exercises the stop and adoption candidate with real bounded workloads:

```sh
python3 scripts/headless-lifetime/label/gate2.py
```

The default suite runs three staggered fork races (128 MiB touched memory), three
child-SIGCONT races, zombie/setuid noise, controller/Supervisor/combined loss followed
by kernel-label rediscovery, delegation, a Mach extension attempt, and SwiftPM
compatibility. `--case race --repetitions 1` selects a development slice. Owner-loss
cases use disposable stand-ins; they do not qualify the production recovery protocol.

Each stop has a five-second candidate bound and five seconds of external effect
observation. A separate labelled domain and an unsandboxed sentinel must keep running.
Workloads have 30-second backstops and an external audit-token rescue owner. Never rely
on a stopped workload's own timer. No operator runtime or credentials are used.

The runner retains manifests, raw scanner traces, process audit identities, marker
files, exact commands, source/binary/profile hashes and recursive `SHA256SUMS` in a new
`gate2-<timestamp>` evidence directory. `FIXTURE_PASS` is bounded case evidence; an
unavailable required experiment is `UNRESOLVED`, an invalid fixture is `HARNESS_LIMITED`,
and candidate failure is `NO-GO`. Rescue cleanup is separate from candidate success.

Interruption replay (expected nonzero exit with `INTERRUPTED` and confirmed rescue):

```sh
python3 scripts/headless-lifetime/label/gate2.py --case race --repetitions 1 --interrupt-after-ready
```

The suite also runs `label_scan_faults.c` before the real-process cases. It stubs the
process APIs to exercise failed/truncated enumeration, missing metadata, changed
identity and inaccessible remembered members without sending real signals. A PASS
there is a logic regression result, not kernel ownership proof.

Large JSONL traces are stored as deterministic `.gz` archives. Each case's
`compressed_logs` lists the original path, uncompressed hash and archive; use
`gzip -dc <archive>` to read the exact log. Source snapshots are retained under
`sources/`; the top-level checksums cover every retained file.

The noise case runs a live `/usr/bin/top -l 32 -s 1` (set-id, no authentication) after T0
and kills it by pid after the stop; an interrupted run leaves it to exit within 32
seconds. SwiftPM must reach the specific nested `sandbox_apply` denial;
loader, working-directory, SDK or license-check errors remain `UNRESOLVED`.

## S03 separate Supervisor prototype

`supervisor/` holds a bounded Supervisor, a server stand-in and the S03 runner:

```sh
python3 scripts/headless-lifetime/supervisor/s03.py [--case NAME]
```

Each case uses a temporary runtime home under `/private/tmp`, the S02 label scanner and
bounded `label_workload` modes (`chatty` writes numbered stdout lines, `flood` writes up
to 64 MiB, `probe` checks its fds and tries to reach the Supervisor). Fault markers kill
the controller or Supervisor between intent, prepare, spawn, launch record and receipt,
cap the journal with `RLIMIT_FSIZE`, break the profile or a helper, or shift the
Supervisor's wall clock. `--case sleep-resume` is operator-run: it asks you to sleep the
Mac for at least 30 seconds and is not part of the default suite. Evidence goes to
`.scratch/seatbelt-supervisor/validation/s03/`; see `failure-inventory.md` and
`decision.md` there.

## S04 packaged Supervisor

`supervisor-native/` is a disposable Rust helper (own Cargo workspace, not
`crates/supervisor`) that speaks the S03 protocol and journal format and shells out to the
bundled `label_scan`. `package.py --mode adhoc|development` builds a signed
`RushDinoS04.app` (development mode uses the local Apple Development identity with the
hardened runtime) and writes `package.json` with cdhashes and designated requirements.
The controller verifies the helper (`codesign --verify --strict -R`, pinned cdhash,
protocol version) before spawning it; the helper pins the scanner's SHA-256. The helper
compiles each profile from typed `start` fields (`read_paths`, `write_paths`,
`protected_paths`, a `loopback-port` grant or `loopback_ports`, an `env` map). Every grant
also excludes `<grant>/.rushdino` and `<grant>/.supervisor`. The helper rejects
non-canonical paths and grants that overlap its own home, and places an optional task
socket, passed with `SCM_RIGHTS` on the control socket, at fd 3.

```sh
python3 scripts/headless-lifetime/supervisor-native/qualify.py [--mode adhoc development]
```

runs, per signing mode: packaging, helper identity cases, launch/resource/throughput/build
measurements (`s04.py`), the S03 suite against the native helper, and S02 Gate 2 with the
bundled scanner, and the S01 probe launched only through the packaged helper
(`s01_probe.py --package <package.json>`, L14); then the S01 probe once on the host.
Evidence goes to `.scratch/seatbelt-supervisor/validation/s04/`. Distribution is ad-hoc
signed without notarization.

## H02 L06/L14 in packaged mode

`supervisor-native/h02.py` drives the S04 bundle, per signing mode, through two #92 rows:

```sh
python3 scripts/headless-lifetime/supervisor-native/h02.py [--mode adhoc development] [--case l06 l14]
```

L06: a `/bin/sh` root starts a `label_workload steady` tree (setsid, double fork, reparented
writer) and a TERM/HUP-ignoring loop, prints `$!` and exits 0. The runner checks the
execution stays owned after the root is gone, then stops it by cancel, deadline, or
Supervisor SIGKILL + restart (adoption); `drain` lets descendants finish and checks
`exited` is recorded only after their last write. L14: from inside one packaged domain, the
`h02_probe.c` child and a setsid grandchild repeat the H02 file/symlink/credential/keychain,
TCP, Unix socket, environment and alternate-CLI denials plus the S01 protected-path (`.rushdino`,
`.supervisor`) read/stat/write/rename/symlink denials, with unconfined controls, and a
Rust (`cargo test` red → edit → green, doctests) plus C edit/build/check runs with the
toolchain read-only. The optional `loopback_ports` grant covers the explicit network
fixture. SwiftPM is recorded as known incompatible. Without `--skip-replays` the S03 suite
and S04 identity cases are replayed against each package. Evidence goes to
`.scratch/seatbelt-supervisor/validation/h02/`; see `failure-inventory.md` there.
