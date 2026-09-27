# S01 bounded validation result

Run: `20260927T015405201695Z`
Host: 26.5.2 / arm64
Backend: `/usr/bin/sandbox-exec`
Launcher: packaged helper `/private/tmp/l14-baseline/RushDinoS04.app` (adhoc, cdhash `076eaae1795a282a81cb8d7227c61a225fe5434d`)
Overall: **NO-GO**

Task/admin channels are disposable fixture protocols. No production CLI or Supervisor was exercised.

| Case | Status | Detail |
| --- | --- | --- |
| `unsupported_domain_and_proxy_grants` | **PASS** | Each unsupported grant sent to the packaged helper; no prepare record and no workload marker. |
| `deny_default_protected_paths_channels_and_useful_work` | **NO-GO** | Real sandbox-exec child and child process; synthetic task/admin fixture channels. |
| `synthetic_keychain_item_denial` | **HARNESS_LIMITED** | Uses the reused Security.framework helper and a synthetic-only keychain; requires an accessible unconfined baseline and a denied item query in the workload. |
| `narrow_loopback_grant_and_unrelated_denials` | **NO-GO** | One live loopback grant; unrelated live TCP, HTTP, and Unix listeners denied. |
| `fail_closed_preflight_no_workload_marker` | **NO-GO** | Packaged helper faults (invalid profile, missing actor, protocol mismatch), missing helper, and grants that are relative or cover the helper home: no prepare record, no workload marker. |
| `read_only_toolchain_work` | **NO-GO** | A real SDK compile consumes a host-writable synthetic toolchain header outside the project; only the confined write-open must fail. The profile grants writes only under the project. |
| `fixture_task_and_admin_authority_separation` | **NO-GO** | Separate inherited socketpairs authenticate possession of fixture capabilities; task calls cannot obtain operator authority. Production protocol integration remains #98. |
| `ambient_launcher_service_delegation` | **NO-GO** | Actual root and child launchctl submit requests target only unique fixture jobs and temporary markers. The same unconfined host route must work. |

Outer fixture cleanup: **confirmed**; this is recorded separately from sandbox behavior.

Replay: `python3 scripts/headless-confinement/s01_probe.py --package /private/tmp/l14-baseline/package.json`
