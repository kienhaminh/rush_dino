# Sandbox validation suites

Bounded macOS validation for the headless runtime (#92): Seatbelt confinement, process
membership, execution lifetime, and the packaged helper that combines them. These are
fixture harnesses, not production code; they write evidence under
`.scratch/seatbelt-supervisor/validation/`, a local folder that git ignores, and never
touch a real RushDino home or credential. Entry points start with `run_`; other files are
modules they import.

| Directory | Checks | Stage / #92 rows | Entry points |
| --- | --- | --- | --- |
| `confinement/` | File, credential, keychain, network, descriptor, environment and delegation boundaries; useful coding with a read-only toolchain | S01 (#140), L14 | `run_confinement.py`, `run_interrupt_cleanup.py` |
| `membership/` | The Seatbelt label marks every process of an execution; the scanner stops them all | S02 (#141), L01, L02, L07, L10, L13 | `run_spawn_membership.py` (Gate 1), `run_control_races.py` (Gate 2) |
| `lifetime/` | Crashes, owner loss, deadlines, cancellation, journal faults, root exit, sleep/resume | S03 (#142), L03–L06, L08, L09, L12 | `run_fault_suite.py` |
| `packaged-helper/` | Signed Rust helper: identity, budgets, and replays of the other suites through it | S04 (#143), L06, L11, L14 | `run_qualification.py`, `run_identity_and_perf.py`, `run_lifetime_and_confinement.py`, `build_bundle.py` |

Decisions and manifests under `.scratch/` record the paths used when they ran:

| Recorded path | Current path |
| --- | --- |
| `scripts/headless-confinement/s01_probe.py`, `s01_interrupt.py` | `confinement/run_confinement.py`, `run_interrupt_cleanup.py` |
| `scripts/headless-confinement/s01_<name>.py` | `confinement/<name>.py` (`s01_launch` → `direct_launcher`, `s01_policy` → `profile`, `s01_packaged` → `via_packaged_helper`) |
| `scripts/headless-lifetime/label/gate1.py`, `gate2.py`, `gate2_owner.py`, `gate2_support.py` | `membership/run_spawn_membership.py`, `run_control_races.py`, `owner.py`, `support.py` |
| `scripts/headless-lifetime/supervisor/s03.py` | `lifetime/run_fault_suite.py` |
| `scripts/headless-lifetime/supervisor-native/qualify.py`, `s04.py`, `h02.py`, `package.py` | `packaged-helper/run_qualification.py`, `run_identity_and_perf.py`, `run_lifetime_and_confinement.py`, `build_bundle.py` |

The earlier H02 NO-GO probes (`scripts/headless-confinement/probe.py`,
`scripts/headless-lifetime/probe.py`) are not kept; replay them from the commits their
decisions cite.

## Confinement

```sh
python3 scripts/sandbox-validation/confinement/run_confinement.py [--package <package.json>]
```

Eight cases against a synthetic project, runtime home, keychain, listeners and launchd
jobs. Without `--package` the fixture launches its worker through `sandbox-exec` with its
own profile (`direct_launcher.py`, `profile.py`); with `--package` the packaged helper is
the only launcher and generates the profile (`via_packaged_helper.py`).
`run_interrupt_cleanup.py` interrupts a run and checks conservative cleanup reporting.
Evidence goes to `.scratch/seatbelt-supervisor/validation/s01/` by default.

## Membership

`membership/` probes the #141 Seatbelt-label candidate: a unique `mach-lookup` rule in the
deny-default profile marks every process of one execution, and `label_scan` classifies
processes through `sandbox_check_by_audit_token` (private SPI). Gate 1 checks whether a
member can lose the label:

```sh
python3 scripts/sandbox-validation/membership/run_spawn_membership.py
```

Evidence goes to `.scratch/seatbelt-supervisor/validation/s02/label/`. See
`failure-inventory.md` and `decision.md` there. The gate starts no fork loops, samples for
3 seconds per case and kills every tracked process afterwards; rescue kills never count
as a pass.

Gate 2 exercises the stop and adoption candidate with real bounded workloads:

```sh
python3 scripts/sandbox-validation/membership/run_control_races.py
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
python3 scripts/sandbox-validation/membership/run_control_races.py --case race --repetitions 1 --interrupt-after-ready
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

## Lifetime

`lifetime/` holds a bounded Supervisor, a server stand-in and the S03 runner:

```sh
python3 scripts/sandbox-validation/lifetime/run_fault_suite.py [--case NAME]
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

## Packaged helper

`packaged-helper/` is a disposable Rust helper (own Cargo workspace, not
`crates/supervisor`) that speaks the S03 protocol and journal format and shells out to the
bundled `label_scan`. `build_bundle.py --mode adhoc|development` builds a signed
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
python3 scripts/sandbox-validation/packaged-helper/run_qualification.py [--mode adhoc development]
```

runs, per signing mode: packaging, helper identity cases, launch/resource/throughput/build
measurements (`run_identity_and_perf.py`), the S03 suite against the native helper, and S02 Gate 2 with the
bundled scanner, and the S01 probe launched only through the packaged helper
(`run_confinement.py --package`, L14); then the S01 probe once on the host.
Evidence goes to `.scratch/seatbelt-supervisor/validation/s04/`. Distribution is ad-hoc
signed without notarization.

### L06/L14 through the packaged helper

`run_lifetime_and_confinement.py` drives the S04 bundle, per signing mode, through two #92 rows:

```sh
python3 scripts/sandbox-validation/packaged-helper/run_lifetime_and_confinement.py [--mode adhoc development] [--case l06 l14]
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
