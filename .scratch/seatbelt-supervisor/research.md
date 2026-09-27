# Seatbelt and a separate Supervisor: research

Date: 2026-09-26. Decision input for [specification](spec.md).
Repository inspected: `feat/headless-command-interface` at `bfa1634`, including the
uncommitted lifetime investigation. Main `dev` was read at `6721079`; no checkout was
reset or merged for this documentation task. Local host: macOS 26.5.2 (25F84), arm64.

## Conclusion

Follow-up: [S02 capability matrix and bounded NO-GO](validation/s02/decision.md)
records the source audit after PR #122 merged at `88fc1d4`. No assessed native
primitive qualified; the original research context below is preserved as historical.

The user selected native macOS Seatbelt for resource confinement and a separate
Supervisor for execution management. This is a valid separation of responsibilities.
It does **not** supply a proven native primitive for complete descendant ownership
and bounded shutdown after Supervisor death. Keep that release requirement and its
feasibility gate explicit. No VM or privileged installation is selected.

The implementation plan therefore has two parts: qualify the missing native lifetime
mechanism through bounded validation tickets; integrate a successful mechanism through
the existing headless production tickets. An additional helper, heartbeat or PID scan
alone cannot be the evidence used to open #92.

## Verified platform facts

### R1. Resource policy is inherited; inherited authority also matters

Apple's installed [sandbox(7)](/usr/share/man/man7/sandbox.7) says new processes inherit
their parent's sandbox. Restrictions generally apply when acquiring resources; an
already-open writable descriptor can remain usable. Consequently the launch boundary
must sanitize descriptors as well as environment and filesystem policy. This is a
platform fact, not evidence that our complete launch implementation already does so.

Apple's installed [sandbox-exec(1)](/usr/share/man/man1/sandbox-exec.1) documents profile
selection and marks the command deprecated. The implementation needs explicit host and
distribution qualification. Deprecation alone neither proves a resource escape nor
establishes future compatibility. Replay the documentation lookup with `man 7 sandbox`
and `man sandbox-exec` on each claimed supported host.

### R2. launchd group cleanup is narrower than execution ownership

Apple's [launchd.plist source, AbandonProcessGroup](https://github.com/apple-oss-distributions/launchd/blob/main/man/launchd.plist.5)
and installed [launchd.plist(5)](/usr/share/man/man5/launchd.plist.5) describe cleanup of
processes sharing the job's process-group ID. `ExitTimeOut` describes TERM-to-KILL
timing when stopping a job. Neither description establishes ownership of descendants
that moved to another group. This is consistent with, but separate from, the measured
failures below. Installing or restarting a launchd job does not prove the strict contract.

### R3. Denying direct session changes does not cover every creation route

Apple's [XNU spawn path](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_exec.c#L4190)
handles spawn group/session attributes inside the kernel, including
`POSIX_SPAWN_SETSID` via `setsid_internal`. In the retained local probe, denying direct
`setsid`/`setpgid` calls did not deny the tested spawn-attribute variants. A candidate
must cover both routes; the public source is not a guarantee about every shipped kernel.

### R4. kqueue is not an automatic descendant registry on macOS

Apple's [event header](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/event.h)
marks `NOTE_TRACK`, `NOTE_TRACKERR` and `NOTE_CHILD` unsupported since 10.5. The current
[process filter implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_event.c#L1031)
rejects those flags with `ENOTSUP`. The installed SDK header agrees. Therefore a design
copied from another BSD using `NOTE_TRACK` is not a macOS ownership solution.
Inference: ordinary event observation plus later enumeration does not by itself prove
membership before a child's first effect or eliminate fork/exit races.

### R5. Identity-safe signalling is a separate problem from membership

Apple's [libproc header](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/wrappers/libproc/libproc.h#L38)
marks its interfaces private and subject to change, and declares audit-token signal
operations [later in the same header](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/wrappers/libproc/libproc.h#L120).
The local probe rejected stale generations and used captured fixture identities for
rescue. That establishes a measured property for known identities on one host. It does
not establish trusted identity acquisition for every descendant, owner-death cleanup,
or supported distribution. A PID plus a separate start-time check still leaves a
check/action race; a candidate must justify the actual control primitive.

### R6. Existing products validate the resource approach, not our lifetime promise

- [Cursor's first-party design](https://cursor.com/blog/agent-sandboxing) describes
  native Seatbelt through `sandbox-exec` for local agent workloads and the latency and
  memory considerations behind that choice. It is not a benchmark for RushDino.
- [Anthropic Sandbox Runtime](https://github.com/anthropics/sandbox-runtime#network-isolation-architecture)
  describes Seatbelt allowing specific localhost proxy ports, with the proxies
  enforcing destination rules. Its defaults and escape modes must not be copied as
  RushDino's grants. A proxy environment variable alone is not enforcement.
- [Codex's Seatbelt implementation](https://github.com/openai/codex/blob/main/codex-rs/sandboxing/src/seatbelt.rs)
  is a concrete Rust reference for profile construction, path handling and managed
  network configuration. It is not evidence that RushDino's strict owner-death
  requirement has been satisfied.

These are moving upstream URLs, inspected on the date above. Any code reuse must pin
a revision, inspect its license and revalidate its behavior. No dependency is adopted
by this research note.

## Existing measurements, not new experimental results

| Evidence | What it establishes | What it does not establish |
| --- | --- | --- |
| [Original H02 decision](../headless-command-interface/validation/h02/decision.md) | Tested path/symlink/credential/network/private-channel and C build fixtures passed; detached child survived group stop and Supervisor death | General ownership, all hosts, Developer ID distribution |
| [Lifetime follow-up](../headless-command-interface/validation/lifetime/decision.md) | Five launchd/group-filter cases were NO-GO; even measured same-group noncooperative child survived root death | Exhaustive impossibility of native macOS implementations |
| [Final lifetime manifest](../headless-command-interface/validation/lifetime/evidence/20260926T064543915626Z/manifest.json) | Retained source hashes, timelines, effects and rescue cleanup for the current probe | Production runtime integration |

No new process fault injection was run for this research task. Outer fixture rescue
is deliberately excluded from candidate success. The historical VM proposal in the
probe decision is superseded as a delivery direction by the user's native selection;
the failed measurements remain unchanged.

## Engineering decisions and unresolved proof

**Selected design:** an out-of-process Rust Supervisor, one per active command task,
with independently cancellable domains for each `exec.process`. RushDino keeps domain
authorization, Plan semantics and the durable admission ledger. Seatbelt confines each
workload; a qualified lifetime backend must provide complete domain membership and
termination. The Supervisor does not receive the operator credential store.

**Unresolved:** a supported native mechanism satisfying membership, atomic identity and
shutdown after actual owner death. S02 must document the primitive or record NO-GO
without manufacturing a success result. S03 then qualifies the separate Supervisor
with that mechanism. A surviving Supervisor can handle server death; its own death
requires independent enforcement and a separate fault test.

**Performance hypothesis:** native execution avoids a guest OS, but helper startup,
policy preparation, IPC, journal writes, output and any proxy have costs. S04 measures
those costs; no numerical overhead claim is made now.

**Distribution:** `macos/Package.swift` targets macOS 26. Start qualification on macOS
26 arm64 and record exact builds. Do not infer Intel or all macOS 26 builds from this
single host. Private APIs and deprecated launch interfaces require explicit support
decisions; extra entitlements, root helpers and narrower executable compatibility are
outside the selected scope.

## Dependency freshness

GitHub inspected on 2026-09-26: #81 and #83 are closed; #84, #85, #86 and #88 remain open.
The local `dev` contains spend-ledger and Epoch migrations, but this feature worktree
does not yet contain those later merges. Closure is not proof of every required hook.
Revalidate the integrated prerequisite behavior before starting production tickets;
do not implement excluded Phase 1 work or silently remove its dependencies.
