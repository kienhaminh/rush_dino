# Seatbelt-label candidate: failure inventory

Prepared before the label probe, from #141 (Seatbelt-label candidate section), the
#139 owner-loss decision and two independent reviews. The candidate: each execution runs
under the deny-default profile plus a unique `(allow mach-lookup (global-name
"rd.dom.<nonce>"))`; a process is a member iff that name is allowed and a sibling
control name is denied, checked through its audit token with
`sandbox_check_by_audit_token`. Stop is a SIGSTOP fixpoint, then SIGKILL by audit token.

A case fails the candidate when a live process created by the execution is not
classified as a member, a non-member is classified as a member, or a stop reports
`confirmed_stopped` while a member or its later effect exists. Uninspectable processes
are `uncertain`, never "not a member".

## Gate 1: label loss (run first; any escape is NO-GO)

| Case | How the label could be lost | Observable check |
| --- | --- | --- |
| G1-control | Harness or predicate is wrong | Plain exec of `/bin/sleep` inside the domain is a member; the harness process and an unrelated sentinel are not. |
| G1-appsandbox | Exec of an App-Sandbox-entitled binary replaces the Seatbelt profile with an app container profile | Exec Calculator inside the domain. Every observed live process from the exec is a member or dies; record its lifetime, exit and any LaunchServices-started process. |
| G1-nested | `sandbox-exec` inside the domain applies a tighter profile that denies the label | Nested profile denies the label name. Pass if the nested launch fails or its process is still a member. |
| G1-selfinit | `sandbox_init` in a member stacks a profile that denies the label | Record return value and errno; the process must still be a member afterwards. |
| G1-spawnmac | `posix_spawn` with Sandbox MAC policy data replaces the child label | Record spawn result; any spawned child must be a member. |
| G1-setuid | Setuid exec changes uid so the scan cannot inspect the process or skips it by uid | Exec `/usr/bin/su` with a blocked stdin. Record exec result and uid; a live non-inspectable child is `uncertain`, never absent. |

## Later cases (not run in gate 1)

| Case | Failure | Observable check |
| --- | --- | --- |
| Fork in flight | A fork that completes after its parent is seen stopped is missed; stop reports `confirmed_stopped` | Parent with a large address space forks in a loop; stop must confirm only after every observed member (pid + pidversion) exited and no later effect exists. |
| Uncertain noise | Setuid tools, zombies, `proc_pidinfo` failure or a truncated PID list give false `unconfirmed` or a silent miss | Start setuid tools and zombies after T0; size the PID buffer from the kernel; record a per-PID reason. |
| Delegation | An allowed mach service or XPC launch starts work outside the domain | For each allowed `mach-lookup` name, try a launch-on-behalf; require denial or no effect. |
| Member signals | `signal (target children)` lets a member SIGCONT a stopped member | Allow it and race SIGCONT against the stop fixpoint. |
| Sandbox extensions | A member consumes an extension that allows the control name | Issue an extension for the control name outside the domain, pass it in, and check classification. |
| Adoption | Restart loses or confuses domains | Kill scanner and harness, restart from the persisted nonce; no false member or miss, stale nonce adopts nothing. |
| Compatibility | Self-sandboxing tools fail inside the domain | Record SwiftPM and a `sandbox_init` tool outcome as a known cost. |

## Evidence rules

Each run writes a new directory with the profile, nonce, source and binary hashes,
exact commands, per-sample process observations (pid, pidversion, ppid, uid, status,
classification), effect markers and rescue cleanup. Rescue signals never count as a
pass. No root, launchd job, entitlement or real runtime home is used.
