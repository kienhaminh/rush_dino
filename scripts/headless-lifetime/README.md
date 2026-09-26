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
