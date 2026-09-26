# H02 lifetime follow-up decision

Status: measured NO-GO for the launchd/group-filter candidate; #92 remains blocked.

## Decision being tested

Can an ordinary local macOS launchd job become an enforceable ownership domain by
combining job cleanup with denied direct session/group changes? The original H02
probe rejected plain process groups. This follow-up tests the strongest bounded
variant identified in a single independent advisor consultation.

## Measured result

[Manifest](evidence/20260926T063449429895Z/manifest.json) · [commands](evidence/20260926T063449429895Z/commands.jsonl) · [checksums](evidence/20260926T063449429895Z/SHA256SUMS).

On this macOS host, direct `setsid`/`setpgid` calls under the syscall filter returned
EPERM; both spawn attributes still established a separate group, and the session
attribute established a separate session. The inherited deny-default fixture profile
also permitted these spawn paths. Ordinary syscall denial is not immutable membership.

Each launchd root was terminated with SIGKILL using its captured audit identity.
The mutator ignored SIGTERM. After five seconds, it was still live by an identity
lookup and kept writing throughout another five-second observation window:

| Case | Child outside root group | Marker at 5 seconds → end | Outcome |
| --- | --- | --- | --- |
| same-group | false | 262 → 514 bytes | NO-GO |
| detached | true | 264 → 513 bytes | NO-GO |
| restricted-direct | false | 261 → 516 bytes | NO-GO |
| restricted-spawn-session | true | 265 → 515 bytes | NO-GO |
| restricted-spawn-group | true | 264 → 513 bytes | NO-GO |

The same-group control also failed: keeping membership alone would not establish
bounded forced cleanup for this launchd configuration. `ExitTimeOut=1` and
`AbandonProcessGroup=false` did not satisfy the measured owner-death requirement.
No claim is made about every possible launchd configuration.

All five stale-generation signal attempts returned ESRCH while the actual live
fixture continued. Correct captured identities allowed forced rescue termination.
The harness verified every recorded identity absent, markers stopped, each unique
launchd service removed and the temporary directory deleted. Rescue did not count
as candidate success. Local C compilation and ad-hoc signature verification passed.

An earlier pilot used audit-token signal 0 for liveness; that API returned EINVAL.
The runner classified it HARNESS_LIMITED. The corrected run uses audit-token path
lookup for observation. Pilot fixture identities were separately confirmed absent
and its retained temporary directory removed. Its lifetime classifications are not
used as evidence for this decision.

## Qualification limits

This rejects necessary conditions for L02/L04/L08 in the tested candidate. The
stale-generation fixture probes one part of L10; it does not prove trusted membership
acquisition for arbitrary descendants, real PID recycling, or public API stability.
L01–L14 are not all implemented or passed. Fork-race, production recovery, controller
and helper roles separately, full coding/confinement regression, and supported
packaging remain unqualified. No downstream gate is opened. Additional variants of
this rejected candidate are not implemented merely to enumerate more failures.

## Primary-source constraints

- Apple's [launchd job contract](https://github.com/apple-oss-distributions/launchd/blob/main/man/launchd.plist.5)
  describes `AbandonProcessGroup` cleanup in terms of the job's process group.
  That does not establish cleanup of a descendant that has left that group.
- Apple's [spawn implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_exec.c)
  applies `POSIX_SPAWN_SETSID` and `POSIX_SPAWN_SETPGROUP` using internal kernel calls.
  Inference to test: denying direct syscall entry may leave those routes available.
- Apple's [libproc header](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/wrappers/libproc/libproc.h)
  exposes audit-token signalling but identifies these interfaces as private and
  subject to change. Its [kernel implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/proc_info.c)
  routes the signal through audit-token identity. This is a candidate signal primitive,
  not descendant membership, owner-failure enforcement or a supported production API.
- Apple's [coalition syscall implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/sys_coalition.c)
  gates management on privileged coalition membership; [coalition termination](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/kern/coalition.c)
  requests termination when the coalition is empty. Neither property provides this
  application with an unprivileged kill-on-owner-death domain.

Public source snapshots inform candidate selection; measured current-host behavior
must be recorded separately. This investigation does not prove that every possible
macOS mechanism is unsuitable.

## Boundary if the candidate fails

The next evaluated option is a local macOS VM per independently cancellable execution
domain. Apple documents [macOS guests and shared directories on Apple silicon](https://developer.apple.com/videos/play/wwdc2022/10002/).
This would change the current host-tool/no-VM boundary and incur guest provisioning,
RAM/disk/boot costs and guest toolchain maintenance. It requires an explicit scope
choice before implementation under the lifetime addendum's out-of-scope section.

A VM is not a validated solution. A follow-up must fault the RushDino controller,
Virtualization helper and actual VM execution owner independently; prove forced
termination, sharing/network boundaries and recovery; and rerun useful coding checks.
No VM, system extension, privileged helper or additional entitlement is installed here.

A second product choice is a narrower executable tool set with process creation
mediated or denied. That changes ordinary shell/build compatibility and must not be
silently presented as full host command support. Adding another watchdog or PID scan
alone does not meet the accepted contract.

## Final replay and interruption regression

The [final replay](evidence/20260926T064543915626Z/manifest.json) matches the current
probe sources and confirms the same five NO-GO results and complete fixture cleanup.
The table above preserves the first valid run's counts.

The [real SIGINT check](evidence/20260926T064530739700Z/interruption-check.json) passes:
after the first fixture reports ready, interruption cleans it, produces INTERRUPTED,
and starts no later case. Its job is absent and its temporary directory is removed.
The [cleanup-phase SIGINT check](evidence/20260926T064532343243Z/interruption-check.json)
also passes. In-progress case records now survive interruption, and cleanup defers
SIGINT until ownership checks finish. These fix the two Standards review findings:
continuing the loop after Ctrl-C and losing the current record during cleanup.

Repository gate: cargo check, clippy with warnings denied and all 403 workspace tests
passed. This verifies regression safety of the validation-only changes; it does not
turn the rejected backend into a production implementation.

## Review disposition

- Standards: fixed continued scheduling after Ctrl-C and losing the in-progress
  record when interrupted during cleanup. Real SIGINT checks cover both phases.
- Spec: fixed a fixture self-expiry window that could produce a false fixture pass
  on a delayed host. The child now expires after 29 seconds (independent alarm at
  30), reports its monotonic deadline, and the runner treats an observation at or
  beyond that deadline as HARNESS_LIMITED. Earlier NO-GO evidence observed continuing
  live effects and was not affected by this potential false-pass condition.

No VM architecture change has been authorized. The user requested an explanation
of that option; the proposal remains separate from the implemented probe.

## PR #122 final source replay

After whitespace-only source cleanup and integration of dev `60b7aef`, the
[20260926T074044780612Z replay](evidence/20260926T074044780612Z/manifest.json) again
produced five NO-GO cases with cleanup confirmed. Its source hashes match the merge
candidate. The native Seatbelt/separate-Supervisor direction is now specified in
[the implementation spec](../../../seatbelt-supervisor/spec.md); the historical VM
proposal above is not the selected delivery direction.
