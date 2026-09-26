# H02: macOS confinement feasibility

Run from the repository worktree on macOS with Xcode/Command Line Tools:

```sh
python3 scripts/headless-confinement/probe.py
```

The probe builds and ad hoc signs a disposable helper bundle in a temporary
location. It uses a separate synthetic keychain, project, outside sentinel and
loopback/Unix listeners; no RushDino operator home or login-keychain item is read.
The selected Python/clang executables and SDK are resolved before confinement.
A Seatbelt profile grants read-only toolchain/bootstrap paths, project writes,
and optionally one loopback port. An inherited socketpair carries a synthetic task
token; the token is not in argv or environment and is not passed to grandchildren.

The outer automation sandbox may deny listeners or nested `sandbox-exec` before
the candidate backend is exercised. Such an execution is not valid confinement
evidence. Run the authorized probe outside that outer restriction; never use an
unrestricted worker as a replacement for a failed candidate backend.

Evidence is written under
`.scratch/headless-command-interface/validation/h02/evidence/<UTC-run>/`.
Only text/JSON/profile/diff/hash files are retained. Generated binaries and fixtures
are cleaned up; the synthetic keychain is explicitly deleted with Security.framework.
The mutator has its own 15-second backstop in addition to the harness cleanup.

Exit meanings:

- `0`: every measured requirement and positive host control passed.
- `1`: `NO-GO` for a measured gate failure, or `HARNESS_LIMITED` if the probe itself
  could not produce valid evidence. Read `manifest.json` to distinguish them.
- `2`: `sandbox_unavailable` on an unsupported host or without `sandbox-exec`.

A NO-GO is an expected, useful validation result, not a production feature success.
This prototype does not implement authentication, admission, production CLI commands,
or general descendant ownership. The alternate CLI in the fixture is synthetic.

## Recorded decision

The tested candidate failed process-group escape and abrupt-supervisor-death cleanup.
It passed the recorded filesystem, credential, channel, network-grant and C build
fixtures. See the [decision](../../.scratch/headless-command-interface/validation/h02/decision.md).
A deprecated API label is recorded as a maintenance risk; the rejection is based on
actual continued fixture mutation, not that label alone.
