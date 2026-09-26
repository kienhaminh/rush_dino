# S01 bounded validation result

Run: `20260926T164622081177Z`
Host: 26.5.2 / arm64
Backend: `/usr/bin/sandbox-exec`
Overall: **PASS**

Task/admin channels are disposable fixture protocols. No production CLI or Supervisor was exercised.

| Case | Status | Detail |
| --- | --- | --- |
| `unsupported_domain_and_proxy_grants` | **PASS** | Fixture policy input validation only; not production grant authorization. |
| `deny_default_protected_paths_channels_and_useful_work` | **PASS** | Real sandbox-exec child and child process; synthetic task/admin fixture channels. |
| `synthetic_keychain_item_denial` | **PASS** | Uses the reused Security.framework helper and a synthetic-only keychain; requires an accessible unconfined baseline and a denied item query in the workload. |
| `narrow_loopback_grant_and_unrelated_denials` | **PASS** | One live loopback grant; unrelated live TCP, HTTP, and Unix listeners denied. |
| `fail_closed_preflight_no_workload_marker` | **PASS** | Actual Seatbelt profile preflight plus fixture-only backend and protocol failures. Production error mapping is not exercised. |
| `read_only_toolchain_work` | **PASS** | A real SDK compile consumes a host-writable synthetic toolchain header outside the project; only the confined write-open must fail. The profile grants writes only under the project. |
| `fixture_task_and_admin_authority_separation` | **PASS** | Separate inherited socketpairs authenticate possession of fixture capabilities; task calls cannot obtain operator authority. Production protocol integration remains #98. |
| `ambient_launcher_service_delegation` | **PASS** | Actual root and child launchctl submit requests target only unique fixture jobs and temporary markers. The same unconfined host route must work. |

Outer fixture cleanup: **confirmed**; this is recorded separately from sandbox behavior.

Replay: `python3 scripts/headless-confinement/s01_probe.py`
