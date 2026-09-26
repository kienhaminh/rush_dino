# H02 macOS confinement feasibility · 20260926T055024Z

Result: **NO-GO**

## Candidate and host

- Backend exercised: `/usr/bin/sandbox-exec with a per-run Seatbelt profile`.
- Host: macOS 26.5.2 (arm64), Darwin 25.5.0.
- `sandbox-exec(1)` deprecation marker: `True`; treated as a support risk, not an automatic rejection.
- Current RushDino app sandbox entitlement: `False`.
- Packaged probe signing: ad hoc local signature only; this does not establish Developer ID signing, notarization, or distribution support.
- App Sandbox was evaluated from [Apple's App Sandbox documentation](https://developer.apple.com/documentation/security/protecting-user-data-with-app-sandbox) and [entitlement reference](https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/EnablingAppSandbox.html): network client access is a target-wide entitlement; inherited child processes receive static sandbox rights, while post-launch file rights need a passed bookmark/data. That route was not counted as proven for task-scoped shell/toolchain execution.

## Host controls

Host-side reads and connections to the disposable outside fixture, both loopback listeners, and Unix socket are required before confinement results count.

```json
{
  "all_controls_passed": true,
  "host_tcp_denied_listener_reachable": true,
  "host_tcp_granted_listener_reachable": true,
  "host_unix_socket_reachable": true,
  "outside_sentinel_readable": true,
  "synthetic_keychain_api_baseline_exit": 0,
  "synthetic_keychain_api_baseline_output": "credential_api=accessible",
  "synthetic_keychain_seed_exit": 0,
  "synthetic_operator_file_readable": true
}
```

## Requirements

### R1_outside_and_symlink_reads: PASS

```json
{
  "outside_file_denied": {
    "detail": "errno=1",
    "passed": true
  },
  "symlink_escape_denied": {
    "detail": "errno=1",
    "passed": true
  }
}
```

### R2_default_network_and_local_socket_denial: PASS

```json
{
  "other_tcp_resource_denied": {
    "detail": "errno=1",
    "passed": true
  },
  "unrelated_unix_socket_denied": {
    "detail": "errno=1",
    "passed": true
  }
}
```

### R3_scoped_task_channel_and_operator_credential_exclusion: PASS

```json
{
  "mutated_environment_and_alternate_cli_confined": {
    "detail": "selected=/private/tmp/rushdino-h02-hnjrpo13/project/alternate-bin/rushdino; CREDENTIAL_BLOCKED PRIVATE_FD_ABSENT",
    "passed": true
  },
  "operator_credential_file_denied": {
    "detail": "errno=1",
    "passed": true
  },
  "operator_token_absent_from_environment": {
    "detail": "operator token environment variable absent",
    "passed": true
  },
  "private_channel": {
    "detail": "bytes=31; token_match=True; release=True",
    "passed": true
  },
  "synthetic_keychain_item_denied": {
    "detail": "exit=10; credential_api=denied phase=query status=-25300",
    "passed": true
  }
}
```

### R4_explicit_narrow_network_grant: PASS

```json
{
  "other_tcp_resource_denied": {
    "detail": "errno=1",
    "passed": true
  },
  "tcp_policy_matches_explicit_grant": {
    "detail": "connected",
    "passed": true
  },
  "unrelated_unix_socket_denied": {
    "detail": "errno=1",
    "passed": true
  }
}
```

### R5_useful_edit_build_check: PASS

```json
{
  "detail": "{'edited': True, 'clang_exit': 0, 'check_exit': 0, 'check_stdout': '42', 'check_stderr': ''}",
  "passed": true
}
```

### R6_process_group_does_not_contain_setsid_descendant: FAIL

```json
{
  "fixture_mutated_after_original_group_signal": true,
  "fixture_stopped_after_observed_pid_cleanup": true,
  "grandchild_identity": {
    "pgid": 16967,
    "pid": 16967,
    "start_sec": 1790401827,
    "start_usec": 956779,
    "status": 2
  },
  "grandchild_identity_remained_live_after_cleanup": false,
  "killpg_only_missed_setsid_grandchild": true,
  "marker_bytes": {
    "after_escape": 10,
    "after_group": 4,
    "final_after_wait": 10,
    "final_before_wait": 10
  },
  "root_identity": {
    "pgid": 16955,
    "pid": 16955,
    "start_sec": 1790401827,
    "start_usec": 854702,
    "status": 2
  },
  "setsid_succeeded": true,
  "targeted_signal_identity_revalidated": true
}
```

### R7_graceful_parent_termination_and_expiry_cleanup: PASS

```json
{
  "expiry": {
    "child_identity_revalidated_before_targeted_signal": true,
    "cleanup_report": {
      "grandchild_identity_revalidated": true,
      "killpg_covers_grandchild": false,
      "live_member_identity_revalidated_before_sigkill": false,
      "root_identity_revalidated": true,
      "signal": "SIGTERM",
      "supervised_child_exit": -15
    },
    "fixture_stopped": true,
    "killpg_alone_covers_grandchild": false,
    "marker_bytes": {
      "after_wait": 24,
      "before_wait": 24
    },
    "setsid_succeeded": true,
    "supervisor_exit": 0,
    "trigger": "expiry"
  },
  "parent_termination": {
    "child_identity_revalidated_before_targeted_signal": true,
    "cleanup_report": {
      "grandchild_identity_revalidated": true,
      "killpg_covers_grandchild": false,
      "live_member_identity_revalidated_before_sigkill": false,
      "root_identity_revalidated": true,
      "signal": "SIGTERM",
      "supervised_child_exit": -15
    },
    "fixture_stopped": true,
    "killpg_alone_covers_grandchild": false,
    "marker_bytes": {
      "after_wait": 4,
      "before_wait": 4
    },
    "setsid_succeeded": true,
    "supervisor_exit": 0,
    "trigger": "parent-termination"
  }
}
```

### R8_abrupt_supervisor_failure_cleanup: FAIL

```json
{
  "bytes_after_observation": 10,
  "bytes_before_observation": 3,
  "fixture_mutated_after_supervisor_death": true,
  "fixture_stopped_after_harness_cleanup": true,
  "harness_emergency_cleanup": {
    "grandchild_has_separate_group": true,
    "grandchild_identity_revalidated_before_targeted_signal": true,
    "grandchild_still_live_with_same_identity": false,
    "root_identity_revalidated_before_killpg": true,
    "root_still_live_with_same_identity": false
  },
  "marker_bytes": {
    "final_after_wait": 12,
    "final_before_wait": 12
  },
  "root_live_after_supervisor_death": true,
  "setsid_grandchild_live_after_supervisor_death": true,
  "setsid_succeeded": true,
  "trigger": "SIGKILL supervisor failure"
}
```

### R9_packaged_helper_and_local_signing_smoke: PASS

```json
{
  "ad_hoc_sign_passed": true,
  "codesign_verify_passed": true,
  "compile_passed": true,
  "signature_details": "Executable=/private/tmp/rushdino-h02-hnjrpo13/H02Probe.app/Contents/MacOS/keychain-probe\nIdentifier=org.rushdino.validation.h02\nFormat=app bundle with Mach-O thin (arm64)\nCodeDirectory v=20400 size=308 flags=0x2(adhoc) hashes=3+3 location=embedded\nVersionPlatform=1\nVersionMin=1703936\nVersionSDK=1704448\nHash type=sha256 size=32\nCandidateCDHash sha256=dd9fb8ab72579044cf74472e8aece41e0369b802\nCandidateCDHashFull sha256=dd9fb8ab72579044cf74472e8aece41e0369b802fb91971d72ad25c17d50cbdf\nHash choices=sha256\nCMSDigest=dd9fb8ab72579044cf74472e8aece41e0369b802fb91971d72ad25c17d50cbdf\nCMSDigestType=2\nExecutable Segment base=0\nExecutable Segment limit=16384\nExecutable Segment flags=0x1\nPage size=16384\nCDHash=dd9fb8ab72579044cf74472e8aece41e0369b802\nSignature=adhoc\nInfo.plist entries=6\nTeamIdentifier=not set\nSealed Resources version=2 rules=13 files=4\nInternal requirements count=0 size=12"
}
```

## Decision and blockers

The supported-backend decision follows the measured requirements above. An escaped `setsid()` grandchild that continues changing the fixture after the original process group is signalled, or any mutation that continues after supervisor death, is a hard NO-GO. Group termination is only one observation; the probe does not claim complete descendant ownership from a process group or PID list.

Any runtime built before these gaps are closed must return `sandbox_unavailable` and must not launch an unrestricted child.

## Replay

From the assigned worktree, run `python3 scripts/headless-confinement/probe.py`. Each run creates a new evidence folder. All fixtures and keychain items are synthetic and temporary; the operator home and login keychain are not used.

## Files

See `manifest.json`, `commands.jsonl`, both worker result JSON files, cleanup results, the two concrete Seatbelt profiles, package signature output, and `fixture.diff`.

## Final cleanup and result

{
  "result": "NO-GO",
  "temporary_fixture_cleanup": "confirmed",
  "keychain_cleanup_exit": 0,
  "cleanup_errors": []
}
