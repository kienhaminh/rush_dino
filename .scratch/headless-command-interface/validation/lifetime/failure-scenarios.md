# Lifetime follow-up: failure inventory before implementation

The primary gate remains H02/#92 plus addendum L01–L14. These bounded discrimination
probes do not claim the entire gate passes. Every workload uses synthetic files and
an independent self-exit deadline; rescue cleanup is never candidate success.

## Candidate checks

1. A syscall restriction intended to preserve a launchd process group may not be
   enforced for an ordinary unsigned/ad-hoc helper. Run unrestricted control and
   filtered setsid/setpgid in forked children and preserve exact errno/status.
2. Preventing setsid alone may leave setpgid, spawn attributes, exec, delegation or
   reparenting routes. No passing setsid fixture is general ownership proof.
3. launchd may clean only members still in the original group. A disposable job must
   create both same-group and detached mutators; kill its root, observe both markers
   and independently clean only fixture identities. No persistent LaunchAgents install.
4. A launched workload must stop at a short independent deadline even if outer harness
   setup or teardown fails. Fail/limited runs retain diagnostics and cleanup result.
5. A stable signal operation may accept a stale generation. Use the same live fixture
   PID with an intentionally wrong generation and SIGTERM; its marker must continue.
   Correct identity signal must stop it. No signals to arbitrary/unrelated PID values.
6. Missing platform API, SDK declaration, signing/entitlement, launchd permission or
   failure to spawn is HARNESS_LIMITED/unsupported, never a measured lifetime pass.
7. If the candidate fails a necessary condition, stop expanding it and document the
   architectural constraint. Preserve unchanged H02 production unavailability.

Probe timings, identity acquisition and outer cleanup must be explicit in evidence.

Review regression before correction: Ctrl-C during the first ready fixture must clean
that fixture, stop scheduling later cases, retain an INTERRUPTED report and verify
its launchd service absent. Drive SIGINT from an external parent only after the
probe's ready notification, not after an arbitrary sleep.
A follow-up review identified SIGINT during cleanup itself: retain the in-progress
case record before bootstrapping, defer interruption throughout cleanup, and stop
scheduling afterward. The external check also targets the cleanup-phase notification.
The Spec review also identified self-expiry misattribution under startup/scheduler
delay: an observed stop at or beyond the fixture's own deadline must never count as
backend cleanup. The child reports its actual monotonic deadline for this guard.
