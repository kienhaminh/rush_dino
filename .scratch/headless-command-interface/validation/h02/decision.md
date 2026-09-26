# H02 backend decision

Issue #92. Candidate: per-task Seatbelt profile through `/usr/bin/sandbox-exec`,
private inherited socketpair, process groups plus observed PID/start-time cleanup.

**NO-GO for this candidate. Keep #92 open; M0 does not authorize #93 or later.**
The gate failed on measured descendant lifetime requirements, not on API deprecation.
This result does not prove that every possible macOS backend is unsuitable.

## Evidence

[Manifest](evidence/20260926T054030Z/manifest.json),
[per-requirement results](evidence/20260926T054030Z/summary.md),
[cleanup observations](evidence/20260926T054030Z/cleanup-results.json),
[checksums](evidence/20260926T054030Z/SHA256SUMS).

| Requirement | Observed result |
| --- | --- |
| Outside sentinel and symlink escape | Denied; host controls could read both resources before confinement. |
| Synthetic operator file and Keychain API | Denied; unconfined helper retrieved the synthetic item. No real credential used. |
| Task channel and altered environment/CLI path | Inherited private channel worked; token absent from argv/env; synthetic alternate CLI could not read the operator fixture or inherit its FD. |
| Default network and unrelated Unix socket | Denied; unconfined host controls reached each listener. |
| Explicit network grant | Only the selected loopback port became reachable in the measured fixture. |
| Useful coding workload | Edited C fixture from 41 to 42, compiled with the selected SDK, executed the check successfully. |
| Original process-group cancellation | **FAIL**: a `setsid()` grandchild remained alive; marker grew from 4 to 10 bytes after the original group was signalled. |
| Observed-process graceful termination/expiry | The bounded fixture stopped after explicitly signalling its recorded child identity. Expiry used an actual supervisor deadline. This is not proof of general descendant ownership. |
| Abrupt supervisor death | **FAIL**: after SIGKILL, root and detached grandchild remained live; marker grew from 3 to 10 bytes. |
| Package smoke | Helper compiled, ad hoc signed and passed codesign verification. Developer ID/notarized distribution was not exercised. |

The outer harness then stopped the recorded processes, confirmed the marker no
longer changed, deleted the synthetic keychain (exit 0), and removed temporary
fixtures. Generated app binaries are not committed. Source/helper hashes and the
actual commands are retained in the manifest and command log.

## What must change before M1

The next candidate must bind the lifetime of every descendant to a trusted execution
owner even after `setsid`, reparenting and supervisor failure. A numeric PID or
process-group signal alone is insufficient; recorded start-time checks in this
fixture are not an atomic, general PID-reuse ownership guarantee.

Validate that ownership boundary and its packaged lifecycle, then rerun this fixture
and the missing general ownership cases before selecting a production backend.
Until the gate passes, command execution dependent on it must be unavailable with
`sandbox_unavailable`. Do not add an unrestricted fallback or weaken the accepted
scope/cleanup contract. The user also left Phase 1 #79–#88 outside this branch.

## Evidence limits and replay

This is a local macOS arm64 feasibility result, not a proof over all kernel versions,
all toolchains, or every possible escape. Apple App Sandbox/XPC and other ownership
approaches have not been proven by this run. The API support and signing limits are
recorded separately from the two demonstrated failures.

Replay from the worktree root:

```sh
python3 scripts/headless-confinement/probe.py
```

Expect exit 1 and a `NO-GO` manifest with R6/R8 failures on the recorded candidate.
A `HARNESS_LIMITED` result is not confirmation of those failures. The original run
remains immutable; a replay writes a fresh timestamped evidence directory.

## Replay after harness cleanup correction

The final [replay manifest](evidence/20260926T055351Z/manifest.json) and
[checksums](evidence/20260926T055351Z/SHA256SUMS) confirm the same R6/R8 NO-GO
with all seven other measured requirements passing. This revision owns temporary
resources before setup and records deletion failures without skipping final cleanup
or evidence. Keychain deletion returned 0; temporary directory removal was confirmed.
The table above preserves the original run's marker counts.

## PR #122 final source replay

After whitespace-only source cleanup and integration of dev `60b7aef`, the
[20260926T074041Z replay](evidence/20260926T074041Z/manifest.json) again produced
NO-GO for R6/R8 with confirmed fixture cleanup. Its source hashes match the merge
candidate. Earlier evidence remains immutable.
