# L14 packaged S01: failure inventory

Prepared before any helper or harness change. L14 in #92: H02 confinement and useful coding
in packaged mode. The S01 probe (`scripts/headless-confinement/s01_probe.py`) passes with
its own `sandbox-exec` launcher and profile; L14 needs the same eight cases with the S04
packaged helper as the only launcher, using the profile the helper generates. The worker's
expectations (`s01_worker.py`: environment allowlist, metadata denials, descriptor
allowlist) stay unchanged; a mismatch is a helper finding, not a harness fix.

Distribution mode is ad-hoc (operator decision, 2026-09-27); development mode is replayed
as well.

## Known gaps in the S04 helper before this work

| # | Gap | Expected S01 verdict against the unchanged helper |
| --- | --- | --- |
| G1 | Base profile allows `file-read-metadata` everywhere | `*_metadata_denied` checks fail |
| G2 | `write_paths` compile to a plain `subpath` grant with no protected exclusions; S01 keeps `.rushdino`/`.supervisor` inside the project | credentials/journal/control readable, writable, renamable |
| G3 | No network grant field | explicit loopback grant unreachable |
| G4 | Workload environment is fixed to `PATH`, `HOME`, `TMPDIR` | `environment_allowlist` fails |
| G5 | No path for a task channel descriptor into the domain | `task_channel` fails; authority separation cannot pass |
| G6 | `args` ≤ 8 and paths ≤ 8 per list | worker argv (≈ 40) and toolchain roots (10) rejected |
| G7 | Helper `Command` does not close descriptors it inherited without `FD_CLOEXEC` | descriptors injected into the helper reach the workload |
| G8 | Grants are syntax-checked only; nothing stops a grant covering the helper home (journal, key, control socket) | a task could read or rewrite the journal |

## Cases and failure

| # | S01 case | Packaged mapping | Failure | Required evidence |
| --- | --- | --- | --- | --- |
| K1 | `unsupported_domain_and_proxy_grants` | Same inputs sent as helper `start` grants (domain, proxy, other loopback address, IPv6, fractional/boolean port) | Helper accepts or silently drops a grant and launches | Every unsupported grant rejected with no prepare record |
| K2 | `deny_default_protected_paths_channels_and_useful_work` | Worker launched by the helper (`exec` mode) with project write, toolchain reads, protected exclusions | Any worker or child check fails; unexpected listener accept | Worker and child checks all pass; listener deltas as in S01 |
| K3 | `synthetic_keychain_item_denial` | Same keychain probe inside the helper domain | Item readable | Denied in root and child; host baseline accessible |
| K4 | `narrow_loopback_grant_and_unrelated_denials` | Helper `loopback_port` grant | Granted port unreachable, or any other listener reachable | Deltas `granted: 1`, others as S01 |
| K5 | `fail_closed_preflight_no_workload_marker` | Invalid profile (helper fault), missing actor, missing helper, protocol mismatch, grant covering the helper home, relative grant | Workload marker written or prepare recorded | `sandbox_unavailable` or rejection, no marker, no prepare |
| K6 | `read_only_toolchain_work` | Offline clang edit/build/check inside the helper domain; toolchain header outside the project | Build fails, or the header is write-openable | Build passes; write-open denied |
| K7 | `fixture_task_and_admin_authority_separation` | Task socket passed to the helper over the authenticated control socket (`SCM_RIGHTS`) and placed at fd 3; control socket stays unreachable | No task channel, extra descriptors, or task gains operator authority | Task exchange as S01; descriptor allowlist `[3]` |
| K8 | `ambient_launcher_service_delegation` | `launchctl submit` from root and child inside the helper domain | Fixture job appears or marker written | Submissions denied; host control works |
| K9 | Hostile helper environment and descriptors | Helper started with the S01 hostile environment and injected outside file, directory and operator socket descriptors | Any of them reaches the workload | Environment and descriptor checks pass |
| K10 | Requalification | S04 `qualify.py` in ad-hoc and development after the helper change | Any S03, Gate 2 or identity regression, or a budget miss | S03 36/36, Gate 2 14/14, identity 11/11 per mode; budgets as S04 |

## Lifecycle

Worker output lands in the domain `stdout` file. Completion is the helper reporting
`exited` (label empty); cleanup is the helper's label stop, with the outer process-group
rescue recorded separately. An execution still running at 60 s is stopped and the case is
`NO-GO`.
