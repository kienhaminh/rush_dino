# S01 / #140: Seatbelt resource-boundary result

Date: 2026-09-26. **PASS for the bounded resource fixture on the recorded host.**
Eight measured groups pass. This qualifies the tested resource-policy slice, not a
production CLI, Supervisor, packaged distribution or lifetime backend. #141 is still
NO-GO; #142/#143/#92 and production execution remain blocked.

## Authoritative replay

- [Manifest](20260926T085140445306Z/manifest.json), [case summary](20260926T085140445306Z/summary.md), [commands and process results](20260926T085140445306Z/commands.jsonl).
- [SHA-256 checksums](20260926T085140445306Z/SHA256SUMS), [default profile](20260926T085140445306Z/seatbelt-deny-default.sb), [narrow-grant profile](20260926T085140445306Z/seatbelt-one-loopback-grant.sb).
- [Failure inventory](failure-inventory.md), written before implementation and extended before the integration fixes.

Host: macOS 26.5.2, arm64, Darwin 25.5.0; Xcode macOS SDK 26.2. The manifest records
the compiler, backend and helper identity, exact argv, profiles, effective grants and
eleven source/inventory hashes. Its Git commit is the pre-commit checkout context;
`source_hashes` identifies the exact uncommitted probe bytes used in the replay.

| Group | Observed result |
| --- | --- |
| Useful work and protected project overlap | 31 root checks and 27 child checks pass. Real source edit changes 41 to 42; clang compiles against the SDK and the executable prints 42 with exit 0 |
| Synthetic Keychain | The unconfined helper retrieves the disposable item; both confined root and child helper queries are denied |
| Scoped network | Default denial and one explicit loopback grant behave as expected; live unrelated TCP, HTTP and Unix listeners receive no workload connection |
| Read-only toolchain | The host can open a synthetic header for writing; the confined worker cannot. Real clang reads that header from a separate tool root and successfully builds against the real SDK |
| Fail-closed launch | Malformed/missing profile, missing backend/helper and incompatible admin protocol return fixture `sandbox_unavailable`; no workload marker appears |
| Task/admin separation | Only the scoped task FD reaches the workload; injected file/directory/operator-socket/admin descriptors and secret environment variables do not. Task calls allow project access and deny operator access; environment/PATH mutation cannot reacquire protected authority |
| Ambient delegation | Unconfined `launchctl submit` creates its synthetic marker. Root and child submissions under Seatbelt fail, create no marker and register no job; trusted observations and job cleanup are retained |
| Unsupported grants | Domain/proxy input is rejected by the fixture policy builder without changing the effective profile |

The concurrent symlink fixture performs 1,000 reads while another thread atomically
swaps an alias between safe project content and protected synthetic credentials.
Observed: 491 safe reads, 496 EPERM denials, 2 ENOENT and 11 EINVAL results;
zero reads returned protected content. Other errors are recorded separately and are
not credited as authorization denials. The writer terminates before the case completes.

## Policy and fixture corrections

Every broad read/execute grant excludes protected roots. The project write grant
excludes those roots and the literal ancestor directories that could relocate them.
Only `/dev/null` receives an additional narrow device-write allowance. Synthetic
runtime credentials and Supervisor journal/control paths are inside the granted
project, while writable HOME/cache/temp live in separate project scratch.

The launcher resolves a real Python executable before confinement, avoiding the
developer-tool selection wrapper. The fixture rejects missing observation payloads
instead of treating an absent Keychain result as PASS. Host controls distinguish
Seatbelt denials from pre-existing filesystem permissions or unavailable services.

Task and admin socketpairs model possession of separate capabilities. Their static
synthetic tokens, fixture request handling and alternate CLI are **not production
authentication**. Production peer authentication, protocol integration and error
mapping remain #98; owner death, cancellation and complete membership remain S02/S03.
This M0 fixture does not require those production implementations to claim its narrow
resource result.

## Cleanup and limits

The final replay confirms deletion of the synthetic Keychain, removal of the created
host-control job and absence of all three unique fixture job labels, closure of local listeners, and removal of the
temporary fixture root. Every fixture command has a bounded timeout. Outer rescue is
recorded separately; it is never evidence of a working native lifetime backend.

The same process policy is inherited by real child/helper/compiler/check processes.
This is not proof that the Supervisor can stop arbitrary descendants after its own
death. The one-second delegation observation is backed by failed submissions and
trusted absence checks; it is not a lifetime shutdown bound. Timing fields describe
this fixture only; packaged performance and Developer ID qualification remain #143.

Development runs were used to fix setup errors, the initial overlapping-path policy,
and an absent-observation bug. They are not qualification evidence. Their local debug
artifacts were moved outside this checkout; the final replay is the sole positive
resource result cited here. Original H02 and lifetime evidence was not modified.

## Review and interruption regression

Independent review found that timeout/interruption rescue could be reported as
confirmed merely because temporary files were removed. The corrected harness records
bounded process-group absence separately and always reports cleanup as **unconfirmed**
when rescue was required. It does not infer complete descendant membership from a
numeric process group.

[The real SIGTERM regression](interruption/20260926T085145470587Z/interruption-check.json)
interrupts the probe after its workload marker. Known group absence, synthetic Keychain
and job cleanup, and temporary-root removal were observed. The interrupted probe exits
with `HARNESS_LIMITED` and `cleanup: unconfirmed`; the regression passes because this
conservative classification is preserved. All three retained runs identify the same final
source bytes. Replay the regression with `python3 scripts/headless-confinement/s01_interrupt.py`.

A follow-up review caught startup Git metadata subprocesses outside that guard. They
now run inside it and retain rescue records. [The startup SIGTERM check](interruption/20260926T085107748155Z/interruption-check.json)
uses a temporary delayed Git wrapper; no workload fixture is created. It also confirms
known-group absence while preserving `HARNESS_LIMITED` / `cleanup: unconfirmed`.
Replay with `python3 scripts/headless-confinement/s01_interrupt.py --phase startup`.

The only accepted network request form is an integer `loopback-port` allowance using
Seatbelt's `localhost` selector. Per-address requests (including IPv6), domain/proxy
requests and coerced boolean/fractional ports are rejected. The fixture does not promise
per-address enforcement or production grant authorization.

## Replay

From the selected worktree on macOS, with Xcode command-line tools available:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 scripts/headless-confinement/s01_probe.py
```

Run outside any surrounding tool sandbox that prevents nested Seatbelt, synthetic
Keychain operations or user launchd access. Do not run as root. All workload data and
credentials are synthetic and temporary; the operator's RushDino home is not used.
Exit 0 requires all eight groups to pass and fixture cleanup to complete. Other hosts
or signing configurations require their own qualification; there is no ambient fallback.
