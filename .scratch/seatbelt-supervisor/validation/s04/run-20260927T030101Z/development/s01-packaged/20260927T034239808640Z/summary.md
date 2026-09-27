# S01 bounded validation result

Run: `20260927T034239808640Z`
Host: 26.5.2 / arm64
Backend: `/usr/bin/sandbox-exec`
Launcher: packaged helper `/private/tmp/rushdino-s04-package-development/RushDinoS04.app` (development, cdhash `330390e7386d4cfd61d13293121e6f36214d5662`)
Overall: **PASS**

Task/admin channels are disposable fixture protocols. No production CLI or Supervisor was exercised.

| Case | Status | Detail |
| --- | --- | --- |
| `unsupported_domain_and_proxy_grants` | **PASS** | Each unsupported grant sent to the packaged helper; no prepare record and no workload marker. |
| `deny_default_protected_paths_channels_and_useful_work` | **PASS** | Real sandbox-exec child and child process; synthetic task/admin fixture channels. |
| `synthetic_keychain_item_denial` | **PASS** | Uses the reused Security.framework helper and a synthetic-only keychain; requires an accessible unconfined baseline and a denied item query in the workload. |
| `narrow_loopback_grant_and_unrelated_denials` | **PASS** | One live loopback grant; unrelated live TCP, HTTP, and Unix listeners denied. |
| `fail_closed_preflight_no_workload_marker` | **PASS** | Packaged helper faults (invalid profile, missing actor, protocol mismatch), missing helper, and grants or protected paths that are relative, non-canonical or cover the helper home: no prepare record, no workload marker. |
| `read_only_toolchain_work` | **PASS** | A real SDK compile consumes a host-writable synthetic toolchain header outside the project; only the confined write-open must fail. The profile grants writes only under the project. |
| `fixture_task_and_admin_authority_separation` | **PASS** | Separate inherited socketpairs authenticate possession of fixture capabilities; task calls cannot obtain operator authority. Production protocol integration remains #98. |
| `ambient_launcher_service_delegation` | **PASS** | Actual root and child launchctl submit requests target only unique fixture jobs and temporary markers. The same unconfined host route must work. |

Outer fixture cleanup: **confirmed**; this is recorded separately from sandbox behavior.

Replay: `python3 scripts/headless-confinement/s01_probe.py --package /private/tmp/rushdino-s04-package-development/package.json`
