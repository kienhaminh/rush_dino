# S02 / #141: native lifetime capability decision

Date: 2026-09-26. **NO-GO for selecting a backend from the assessed candidates.**
The bounded investigation is complete; the positive lifetime gate remains unsatisfied.
This is a source-based selection decision, not a new runtime experiment or a claim
that every possible macOS design is impossible. No production launch is enabled.

## Boundary and evidence

The required properties are [L01–L14](../../../headless-command-interface/process-lifetime-spec.md)
and [Supervisor spec §§3–7](../../spec.md): complete membership before the first effect,
inheritance across arbitrary allowed child creation, identity-safe control, independent
per-execution stop, and bounded cleanup after actual owner death. A list of discovered
PIDs cannot establish the first property. A trustworthy token for one process cannot
establish membership of all descendants.

The host is macOS 26.5.2 / 25F84, arm64, Darwin 25.5.0, SDK 26.2. Apple XNU sources
are pinned to `f6217f891ac0bb64f3d375211650a4c1ff8ca1ea`; correspondence to the installed
kernel has **not** been established. [sources.json](sources.json) records exact hashes
of ten upstream files and nine installed references. Source observations describe that
revision; installed-host behavior comes only from the separately retained probes.

Existing runtime counterexamples remain authoritative for the tested candidates:

- [H02 final replay](../../../headless-command-interface/validation/h02/evidence/20260926T074041Z/manifest.json): R6/R8 failed; rescue cleanup was confirmed separately.
- [Lifetime final replay](../../../headless-command-interface/validation/lifetime/evidence/20260926T074044780612Z/manifest.json): five candidates NO-GO, including launchd with group/session filters; rescue cleanup confirmed.
- [Earlier consultation](../../../headless-command-interface/validation/lifetime/consultation.md): used once; this investigation did not request another advisor.

No new workload, owner-death, PID-reuse or fork-race experiment was run for S02.
There is no selected candidate to qualify. No source-audit timing is a runtime cleanup
bound, and there is no new process/effect timeline or rescue-cleanup result to report.

## Capability matrix

“Unproven” means the assessed evidence does not establish the required guarantee.
Each row evaluates the mechanism on its own; combining rows requires a new proof of
the gaps, not an assumption that their strengths compose.

| Candidate / enforcing owner | Membership before effects; fork/exec; session/group changes | Identity and independent domain control | Actual owner death | API / distribution and decision |
| --- | --- | --- | --- | --- |
| Seatbelt / kernel sandbox policy | Resource policy inheritance is described by installed `sandbox(7)`; this does not define a lifetime domain | Resource restrictions do not supply a domain stop operation | No assessed process-termination-on-owner-death contract | Installed `sandbox-exec(1)` is deprecated. **Resource boundary only**; S01 separately validates effects and inherited authority |
| Process group / userspace controller + kernel signal delivery | Initial group membership exists, but tested `setsid`, `setpgid` and spawn attributes escape candidate membership | `killpg` targets a numeric group; it does not recover escaped members | Userspace controller death does not execute its cleanup code | Standard interfaces; **measured NO-GO** in retained probes. [Spawn implementation][spawn-exec] handles group/session attributes inside the kernel |
| launchd job / launchd | Job lifecycle and abandoned-group cleanup do not prove immutable membership of every descendant | Group cleanup scope is not a stable identity for an arbitrary execution tree | launchd manages the job, but tested escaped descendants survive job-owner loss/cleanup | Installed `launchd.plist(5)` `AbandonProcessGroup` / `ExitTimeOut`; **measured NO-GO**, not repaired by the tested syscall filters |
| kqueue process events / observer | [NOTE_TRACK/NOTE_CHILD are rejected with ENOTSUP][kqueue]; attaching after creation is observation, not a pre-effect gate | A notification is not atomic lifetime ownership or a stop primitive | No observer-death termination contract established | Public event API, unsupported tracking flags on Darwin; **reject as sole membership mechanism** |
| PID/PPID scans, inherited FD leases / polling or cooperative helper | Discovery occurs after creation; a child can close an FD, reparent, or escape a group before observation | Check-then-signal retains a reuse race; cooperative protocol does not cover arbitrary tools | Helper loss or ignored/closed lease defeats the assumed cleanup path | **Reject as sole proof** under L01/L06/L08; retained root-exit cases demonstrate one relevant limit. Closed-FD behavior is a required adversarial scenario, not a claimed observation in the retained evidence |
| Audit-token libproc control / kernel per-process identity checks | No automatic all-descendant acquisition is supplied by the assessed API | [Token-based signal/terminate functions][libproc] address per-process identity; fixture self-reports do not prove trusted membership | No owner-loss domain action supplied | Header explicitly marks interfaces private; availability/distribution also require qualification. **Useful partial control, not a backend** |
| Coalitions / kernel coalition machinery plus privileged manager | [Fork inherits coalition membership][fork]; spawn has selection controls. [Termination request][coalition] still permits existing members to fork | Coalition association alone does not establish an unprivileged atomic domain-kill API | [Termination bookkeeping][coalition-internal] waits for activity to drain; it is not proof of forced cleanup on manager death | [Management syscall checks privileged-coalition membership][coalition-permission]. **No qualified in-scope control/owner-failure path** |
| ptrace / kernel tracing relationship + debugger | Tracing one root is insufficient: [child allocation and selective inheritance][fork-flags] plus [flag layout][proc-layout] do not provide a recursive tracing domain | Public [ptrace requests][ptrace] manage tracing of individual processes; trusted control of all descendants remains unproven | [Parent exit kills traced children][traced-exit], a real partial property; untraced children follow the ordinary reparent path | No assessed public follow-fork contract closes pre-effect membership. **Partial owner-death property, not qualified**; see analysis below |
| EndpointSecurity / entitled ES client + kernel event delivery | SDK distinguishes AUTH_EXEC from NOTIFY_FORK; a fork notification alone is not a pre-effect authorization gate | Event identity is useful, but no complete stop domain established here | Bounded all-descendant stop after ES-client death remains unproven | [Client entitlement][es-entitlement], root and Full Disk Access requirements in installed ES headers exceed authorized scope. **Out of scope**, not claimed sufficient even if installed |
| XPC service / launchd | [Service lifecycle documentation][xpc] covers launch/restart/idle termination, not immutable membership of arbitrary fork descendants | Service connection identity does not establish an execution-tree stop boundary | Service restart/termination is not a proof that all workload descendants stopped | Native IPC remains useful for protocol design; **unproven as lifetime backend** |
| Spawn suspended / process-control flags / launcher | Suspending the initial root does not establish descendant membership after it resumes | Initial-root control is not an atomic all-members stop | [PCONTROL flags][spawn] describe starvation responses, not parent-death semantics | **Insufficient on their own**; no assessed backend combines them into the missing invariant |

## Why the tracing property is insufficient

Verified source facts: The child-drain loop in `proc_exit` treats an already-traced child
specially on parent exit and sends SIGKILL. In `forkproc`, the new process is zero-initialized;
the copied `p_forkcopy` region does not contain `p_lflag`; the explicit local-flag
inheritance shown there copies `P_LREGISTER`, not `P_LTRACED`. The public ptrace header
does not expose a recursive follow-fork mode. See [exit][traced-exit], [creation][fork-flags],
[layout][proc-layout] and [requests][ptrace].

Engineering inference: tracing the root and attaching to descendants later cannot be
accepted as membership before their first effect. These sources justify withholding
qualification, not a claim that no debugging mechanism could ever be extended to meet
the contract. A new proposal must identify the actual pre-effect descendant mechanism
and prove its behavior across both fork and posix_spawn before a candidate probe is
warranted. Replacing this gap with PID discovery would repeat a rejected design.

## Decision and downstream state

No assessed, unprivileged native primitive establishes all three missing properties:

1. Complete trusted membership before every child's first effect, including spawn-vs-stop races.
2. Domain-wide control safe against identity reuse while preserving unrelated domains.
3. Independently enforced cleanup after the actual controlling owner dies.

The first three research acceptance criteria of #141 are satisfied. Conditional runtime
criteria remain **not run / unsatisfied**; a NO-GO investigation is not a PASS for them.
Keep #141 open as the positive-proof blocker and remove `ready-for-agent`: another
implementation attempt needs new primitive-level evidence. #142 remains blocked on
positive #140 **and** #141; #143 and #92 remain blocked transitively. S01 resource-policy
work can finish independently. No placeholder Supervisor or production fallback is added.

Reopen candidate implementation only with evidence addressing the specific gaps above,
within current permissions, or a user-approved revision of scope/guarantees. No VM,
root/helper installation, extra entitlement, restricted no-fork catalog or weaker
cleanup contract is selected by this report. Packaging/performance are still unmeasured
S04 work; these findings do not establish a performance cost or UX guarantee.

## Reproduce the source audit

From the selected worktree, with network access:

```sh
python3 .scratch/seatbelt-supervisor/validation/s02/collect_sources.py --output /tmp/rushdino-s02-sources-replay.json
```

The output path must not exist. Compare upstream hashes by `path` with `sources.json`;
installed-reference hashes may differ on another SDK/OS and must be reviewed as such.
The collector only reads references and writes provenance; it never qualifies lifetime
behavior. It fails on unavailable references rather than recording a silent success.

[kqueue]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_event.c#L1031-L1039
[coalition]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/sys_coalition.c#L88-L93
[coalition-permission]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/sys_coalition.c#L208-L222
[coalition-internal]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/osfmk/kern/coalition.c#L2034
[spawn-exec]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_exec.c#L4194-L4211
[fork]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_fork.c#L181-L220
[fork-flags]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_fork.c#L885-L1100
[proc-layout]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/proc_internal.h#L305-L381
[ptrace]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/ptrace.h#L68
[traced-exit]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_exit.c#L2387-L2478
[libproc]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/libsyscall/wrappers/libproc/libproc.h#L120-L125
[spawn]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/spawn.h#L68-L75
[es-entitlement]: https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.endpoint-security.client
[xpc]: https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingXPCServices.html
