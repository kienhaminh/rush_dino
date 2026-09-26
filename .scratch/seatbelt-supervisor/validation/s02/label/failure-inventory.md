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

## Gate 2 implementation inventory and bounds

Prepared before Gate 2 implementation. A fixture PASS is measured evidence only;
source/API compatibility and full Supervisor protocol qualification remain S03/S04.

- Scanner API failures, missing birth time, truncated enumeration, failed allocation,
  stale PID generations and inaccessible remembered members must never confirm stop.
  Enumeration must retry a full buffer; unresolved failure blocks confirmation.
- Fork pressure must allocate and touch real memory at the actual optimization level;
  allocation failure is a fixture failure. Record allocation size and resident memory.
- Fork/setsid/double-fork children record their own audit identities before effects.
  An external observer records marker hashes and scanner rows before, during and after
  candidate stop. Cooperative self-reporting supplements, not replaces, kernel labels.
- Use two independently labelled domains plus an unrelated live sentinel. Stop A must
  leave B and the sentinel running; stale labels and stale audit generations must not
  signal/adopt anything. Persist original domain creation time with nonce for adoption.
- Kill disposable controller/Supervisor stand-ins (separately and together), then start
  a fresh scanner from persisted metadata. This covers kernel rediscovery only, not
  production authentication, journals, output replay, or deadline enforcement.
- Attempt launchctl delegation and every concrete allowed Mach service; the synthetic
  domain label has no registered service. An unavailable extension issuer or denied
  extension consumption is recorded explicitly, not a successful mutation of the label.
- Race child SIGCONT with SIGSTOP using a profile that grants child signalling. Use
  an external rescue owner: a stopped workload cannot enforce its own time limit.
- Noise includes a live setuid attempt outside the domain and an unreaped zombie.
  Fault-injected API failures are separate from real-kernel qualification results.
- Errors, interruption, output blockage, timeout or failed cleanup must retain evidence
  and return nonzero. No fixture rescue can turn candidate failure into PASS.
- Bound each workload to 30 seconds, at most 300 sequential forks and 128 MiB touched
  memory by default. Candidate stop bound is 5 seconds; observe effects for 5 seconds
  after stop. Default race count is 3 with staggered deterministic start delays.
- Harness rescue uses recorded fixture audit tokens; unknown or unreaped survivors keep
  cleanup unconfirmed. No numeric-PID rescue of previously exited processes.
- Retain source/binary/profile hashes, exact commands, original nonce/T0, raw scanner
  samples, workload identity/effect logs, timing, individual verdicts, cleanup and
  checksums in a new run directory. Interrupted runs retain the same artifact shape.

Gate 2's extension fixture uses the three-argument Mach issuer declared in
[WebKit SandboxSPI.h](https://github.com/WebKit/WebKit/blob/main/Source/WTF/wtf/spi/darwin/SandboxSPI.h),
not the two-argument generic issuer. The candidate policy contains no extension-based
Mach grant; an issued/consumed extension must not turn its denied control name into an
allow. API availability and this one extension class remain bounded host observations.
The outside setuid fixture uses `su -Z` with `/dev/null` stdin, never a login attempt;
if no live changed-uid process is sampled, the report must preserve that coverage gap.

## Scanner corrections after the first Gate 2 run

Prepared before changing the scanner, from the first full run (all native stop cases
`unconfirmed` with 166–168 root-owned rows) and a later single-case failure.

- `PROC_PIDTBSDINFO` returns EPERM for other-uid processes, so boot-time root daemons had
  no birth time and were counted in scope. Metadata must fall back to
  `sysctl KERN_PROC_PID` (uid, real uid, ppid, status, start time). A sysctl row whose pid
  differs from the query is not metadata; the process stays uncertain.
- A process born before T0 cannot carry the label, which is attached at fork. The
  fallback must not change that a live process with unknown birth, or a current-real-uid
  setuid process born at or after T0, stays uncertain.
- An unrelated short-lived setuid tool (for example `/bin/ps` run by another app) seen
  only in the single final pass turned a clean stop into `unconfirmed`. The final pass must
  be retried within the five-second bound; confirmation still requires a fully clean final
  pass. A persistent uncertain row must still block confirmation at the deadline.
- A live setuid process outside the domain with the current real uid that outlives the
  bound (for example `sudo` in a terminal) returned `unconfirmed`: a false negative.

## Classification by pid when no audit token is available

Prepared before the change, from an independent review. Rows whose audit token cannot
be read (set-id with the current real uid, or any `task_name_for_pid` failure) are
classified with `sandbox_check(pid, ...)`, bracketed by two reads of the monotonic
`p_uniqueid` (`PROC_PIDUNIQIDENTIFIERINFO`). Parent attribution was rejected: the domain
root's parent is the unsandboxed Supervisor, and `ptrace` attach reparents to the tracer.

- The pid is reused between the checks: the two `p_uniqueid` reads differ, so the result
  is discarded; the row is gone if the pid is dead, otherwise uncertain.
- The process exits between the checks: a dead pid reports deny/deny, which would read as
  foreign; the second `p_uniqueid` read fails and the row is gone or uncertain instead.
- `p_uniqueid` or `sandbox_check` fails or returns an unexpected value: uncertain.
- The pid check says label allowed and control denied: a member that the scanner cannot
  signal by audit token. It stays uncertain with its own reason, blocks confirmation and
  is an escape of the set-id exec denial, not noise.
- Signalling never uses the pid path; only audit-token rows are signalled.
- The outside noise sample must be live, set-id (euid 0 with the current real uid),
  started after T0 and alive through the stop; `/usr/bin/top -l <n>` self-terminates, needs
  no authentication and writes only to `/dev/null`.

## Member exit between scan and signal

Found by S03: a member that exits after it is classified but before its signal makes
`proc_signal_with_audittoken` return `ESRCH` (verified for exited and zombie targets).
Counting that as a signal error made a clean stop `unconfirmed`. `ESRCH` for an audit
token means that exact identity no longer exists, so the row is not a live member; the
remembered identity is still checked by generation before confirmation. Any other
signal failure still blocks confirmation.
