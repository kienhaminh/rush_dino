# Seatbelt and separate Supervisor for headless execution

Status: selected architecture; implementation contract specified; native lifetime
primitive unqualified. Documentation and ticket creation authorized on 2026-09-26.
No production availability or weaker cleanup promise is approved by this document.

Published specification: [#139](https://github.com/kienhaminh/rush_dino/issues/139).

Parent: [headless spec](../headless-command-interface/spec.md), epic #90.
Normative lifetime requirements: [L01–L14](../headless-command-interface/process-lifetime-spec.md).
Research: [primary sources and measured limits](research.md).
Delivery: [ticket DAG](issues/README.md). Public terms follow `CONTEXT.md`.

## 1. Problem and outcome

Agents need to run local coding commands with scoped access, bounded lifetime and
reliable results. Seatbelt constrains resource access. A separate Supervisor manages
launch, output, sessions, cancellation and recovery evidence. The current process-group
and launchd candidates fail required descendant cleanup, so merely adding a helper
cannot finish #92.

Deliver this separation on native macOS, preserving exact argv, existing command
scopes and Plan/Playbook semantics. Qualify the missing ownership primitive before
production launch becomes available. A conclusive NO-GO is a valid research outcome,
but never a release pass; it records the specific remaining decision for the user.

## 2. User stories

1. As an operator, I want commands to access only approved resources, so that unrelated files and credentials stay protected.
2. As an agent, I want a stable execution handle and bounded output, so that I can continue useful work while a command runs.
3. As an operator, I want Cancel to stop the command and all its descendants, so that they cannot keep changing my project.
4. As an operator, I want a timeout or revoked permission to stop work, so that permission has a real lifetime.
5. As an operator, I want a server crash to trigger cleanup, so that work cannot continue unattended.
6. As an operator, I want cleanup to survive failure of its managing program, so that one crash cannot defeat Stop.
7. As an operator, I want uncertain cleanup to remain visible, so that I do not mistake a lost connection for completed work.
8. As an agent, I want retries after a lost reply to return the original execution, so that I do not duplicate effects.
9. As an operator, I want stopping one execution to preserve others, so that unrelated work is not interrupted.
10. As an operator, I want commands to fail before launch on unsupported configurations, so that my restrictions are preserved.
11. As an operator, I want local tools and responsive logs, so that confinement does not make coding impractical.
12. As an operator, I want recovery to preserve completed changes and their evidence, so that a crash does not erase or replay my work.

## 3. Roles and ownership

| Component | Responsibility | Authority boundary |
| --- | --- | --- |
| Server / SystemBroker | Authenticate, admit, reserve limits, bind Project/task/grant, persist receipts, expose adapters | Owns business state and operator approval; never lets agent input choose its principal |
| Separate Supervisor | Own admitted domains; launch, collect output, enforce deadlines, stop, journal observations | Receives immutable execution grants and narrow internal control authority, not operator credentials |
| Seatbelt launcher | Compile/apply the validated resource policy before workload effects | No raw agent-supplied SBPL or unrestricted fallback |
| Native lifetime backend | Enforce domain membership that survives owner failure, identity-safe control and termination | Concrete primitive is S02/S03's proof obligation, not a PID list or process group |
| Workload / task-mode CLI | Execute admitted argv, use only scoped command channel | Never receives Supervisor administration or operator API authority |

The Supervisor is a new small Rust executable, proposed `rushdino-supervisor` in
`crates/supervisor`. Keep policy types/validation reusable in `crates/security` and
server integration behind `SystemBroker`; do not create another Plan service. Final
module names may follow repository conventions at implementation time.

Start one Supervisor per active command task. Give every process execution its own
domain identity and stop boundary. The task's script worker is also owned and bounded;
script completion cannot release still-active process domains. One Supervisor may
manage the task's default two process slots. Its death does not stop its domains; the
next start adopts them (see Owner-loss decision). Existing task/process deadlines and
budgets remain authoritative.

Supervisor lifetime is independent of a CLI client, an agent tool call or a wait
request. Server loss only marks the server absent; the Supervisor keeps enforcing
deadlines and a restarted server re-authenticates and adopts. This is not a background
mode: desktop-background service ownership stays in #118–#120 and adding this
executable does not enable it.

## 4. Seatbelt policy and launch boundary

The trusted server constructs a versioned effective policy from registered roots and
grants. Record its digest, backend version and exclusions with each execution. Reject
unsupported grants before launch rather than widening the policy.

- Start deny-by-default. Allow explicit project/workspace read/write roots, private
  scratch and required read-only executable/runtime/SDK paths. Parent-directory
  metadata allowances must not become broad file-content access.
- Protected runtime state, Supervisor journal/control paths, credentials, keychains
  and unrelated sockets remain denied even under an overbroad selected project root.
  Validate symlinks, rename/path races and writable ancestors of exclusions.
- Clear ambient environment; allow only approved variables plus isolated HOME,
  TMPDIR and caches. Resolve secret references in the trusted path, redact output
  where applicable, and never log raw tokens or resolved secret argv.
- Close every inherited descriptor except intentional stdio and the authenticated
  task channel. No directory descriptor, pre-opened secret, operator socket or
  Supervisor control endpoint may reach a workload. Profile text is trusted input.
- Default network is denied, including operator port 28847, credential agents and
  unrelated loopback/Unix sockets. Initial explicit grants are only for endpoint forms
  proven by the backend. Domain-based grants require a trusted per-domain proxy with
  destination validation and OS enforcement against direct connections; otherwise
  reject that grant as unsupported. Proxy settings alone do not enforce access.
- Deny delegation to ambient launchers/services unless the delegated process enters
  the same qualified ownership boundary before effects. Test actual available routes.
- Missing helper, invalid signature/protocol, invalid profile or unsupported host
  returns `sandbox_unavailable` before workload launch. No ambient shell fallback.

Seatbelt resource restrictions are not dynamically revocable task leases. Revocation
stops existing domains, revokes command-channel authority and closes any scoped proxy
flows; completed writes and already accepted remote effects are not rolled back.

## 5. Private protocol and launch transaction

Use a private inherited local channel for initial server-to-Supervisor setup, and a
separate channel for task-mode CLI host calls. The latter authorizes only that task's
command capabilities. Keep stop/health/control processing independent of output and
host-call backpressure. A reconnect endpoint, if needed, must authenticate a fresh
server generation; filesystem permissions alone do not establish a trusted peer.

The internal versioned protocol includes hello/capabilities, prepare, start, observe,
input, stop and recovery-query. These are internal messages, not new command scopes.
Every control message binds protocol version, server boot generation, Supervisor
generation, task/execution/request identity, expected state version and bounded payload.
Stale, cross-task, duplicate-with-different-payload and unauthorized messages fail closed.
Internal control credentials are separate from workload credentials and never inherited.

Launch sequence:

1. Server validates authority, limits and current grant; atomically persists launch
   intent and request/payload identity with reservations before requesting any effect.
2. Supervisor persists a prepare record, policy digest, deadline and opaque domain
   identity outside workload-writable roots. Preparation cannot run workload code.
3. The qualified backend establishes membership and resource confinement before the
   first workload effect. Cancellation racing this step either prevents launch or
   owns and stops the launched domain. A fork-then-register window is insufficient.
4. Supervisor records launch observation and returns its authenticated identity and
   handle. Server persists the receipt before acknowledging successful admission.
5. Repeated start with the same request and payload returns the existing receipt or
   explicit uncertainty. A lost reply never authorizes a second launch.

There is no atomic transaction spanning SQLite and an OS spawn. Crash points between
steps must resolve through durable intent plus backend evidence. A prepared record
without a launch receipt is not proof that no workload ran. After Supervisor restart,
never execute a pending start merely because its acknowledgement is missing.

## 6. Lifecycle and cancellation

Keep the parent execution lifecycle. Track process cleanup independently as
`pending`, `stopping`, `confirmed_stopped` or `unconfirmed`; these are proposed internal
fields, not a new Plan lifecycle. Root exit, output EOF and absence from a PID snapshot
cannot alone establish `confirmed_stopped`.

| Trigger/observation | Required action/result |
| --- | --- |
| Cancel, deadline, revocation, parent abort, kill switch | Fence further launch/input; persist reason; start the same bounded shutdown path |
| Grace exhausted | Force-stop all domain members through qualified identity/domain control |
| Root exits while descendants run | Retain ownership and reservations; no successful terminal completion yet |
| All members confirmed stopped | Persist evidence; close sessions; release only the relevant process slots; settle the appropriate outcome |
| Cleanup cannot be confirmed | Report cleanup failure/unconfirmed; retain holds; block task continuation; preserve partial effects |
| Effects remain uncertain after confirmed stop | Keep effect outcome `unknown`; stoppage does not prove success |
| CLI disconnect / wait timeout | Return or preserve handle; no implicit cancellation or deadline extension |

Prototype qualification targets, to be pinned or explicitly revised with evidence
before #92 passes: authenticated server heartbeat every 2 seconds; detect loss within
6 seconds of last valid heartbeat; graceful stop up to 2 seconds; force/confirmation up
to 3 additional seconds; externally observe for 5 seconds after the shutdown bound.
Thus explicit stop aims at confirmed stoppage within 5 seconds. Owner loss is not a stop
trigger (see Owner-loss decision): server, Supervisor or combined loss leaves the
execution running under its Seatbelt policy and task deadline. The Supervisor enforces
the deadline while it is alive; after combined loss, recovery enforces it at next start.
No bound is claimed while no RushDino process runs.
These are acceptance targets, not measured current guarantees. Invalid heartbeats
never extend authority. Task/process expiry is never extended by a healthy heartbeat.

Use a host clock that includes sleep for expiry accounting, plus persisted wall-clock
deadlines and boot identity. On wake, fence input/admission and handle expired work
before accepting new work. No claim of executing cleanup while the host is asleep or
powered off; measure sleep/resume separately. Qualify clock changes and stale boots.

## 7. Supervisor failure and recovery

Separate fault tests must kill the server, Supervisor and any real lower-level lifetime
owner individually. Also test their combined loss. If the proposed backend relies on
another helper, identify and kill that helper too. A chain of cooperative watchdogs
does not establish the required invariant.

Recovery treats trusted domain evidence as authoritative for liveness and the server
ledger as authoritative for admission/business outcome. Reconnect only to an
authenticated identity/generation; revoke old task credentials. In M1 a domain already
stopping cannot be revived by recovery. Recovery adopts every still-running domain by its
persisted domain label, verified against kernel evidence, and continues managing it:
output (written to domain-private files, not pipes owned by the dead process), deadline,
cancel and completion. A pending intent is never relaunched or replayed. Host reboot ends old host processes
but does not prove their earlier effects succeeded; old handles cannot address new PIDs.

`execution.reconcile` remains operator/trusted-runtime only, with expected version and
append-only evidence. Abandoning uncertain effects does not release slots while
processes may still act. Missing cleanup evidence keeps the task blocked and visible.

## 8. Persistence, output and desktop

Extend the execution/session/receipt records owned by #95/#98; avoid a parallel domain
ledger competing with Plan tables. Store:

- Task/execution/request/payload identity, server/Supervisor/host boot generation.
- Opaque domain identity, backend/protocol/policy versions and digest, grant version.
- Launch phase and timestamps, absolute deadline, output cursors and stop reason.
- Root exit details separately from domain cleanup status, confirmation time and
  evidence/artifact references; guarded record version and partial/unknown flags.

The Supervisor owns a small durable journal under runtime-private storage; workloads
cannot read or write it. Write intent before effects, bound journal growth, authenticate
recovery and reject corrupt/tampered records. Disk-full/fsync failure before launch
prevents launch; after launch it triggers stop and preserves an unconfirmed result if
evidence cannot be made durable. Garbage collection requires both confirmed stop and
acknowledged server receipt/retention policy. The server's DB remains its sole writer.
New DB migrations follow the current checkout's migration convention; never edit a
shipped migration or assign a stale number in advance.

Drain stdout/stderr independently with bounded memory, deterministic cursors and
explicit truncation/retained-artifact metadata. A full pipe or disconnected consumer
cannot block cancellation. Preserve stdout/stderr ordering within each stream; do not
invent a total order without recorded sequence evidence. Input sequencing is owned by
#99; retry cannot deliver the same input twice. PTY remains unsupported in version 1.

Through `execution.get/wait` and desktop traces show requested stop, confirmed stop and
unconfirmed cleanup distinctly. Never display “Cancelled” as if cleanup succeeded
while effects may continue. Expose a useful reason/evidence link without credentials,
raw control capabilities or implementation-only instructions in ordinary user flows.

## 9. Integration and supported packaging

- #98 adds the new executable, shared contracts, policy compiler and server adapter as
  one launch/get/wait vertical slice after qualification. Version handshake and helper
  identity verification are part of that slice, not deferred until release.
- #99 supplies session I/O and all stop triggers; #105 supplies crash/restart recovery;
  #106 exposes cleanup and evidence in the desktop; #107 qualifies the integrated path.
- Existing `LocalSystemBroker::execute_shell` and coding-agent paths cannot remain an
  unrestricted bypass for command-enabled tasks. Route them through the same admitted
  boundary or reject them in that context; unrelated legacy migration is outside scope.
- Package the helper using existing build/bundle/signing scripts; verify identity,
  protocol compatibility and absence of writable executable replacement paths. Never
  trust an executable just because it has the expected basename or is on PATH.
- Initial qualification matrix: macOS 26 arm64, developer/ad-hoc mode and the actual
  Developer ID/notarized distribution mode. Unsupported combinations remain unavailable.
  Missing signing infrastructure is `HARNESS_LIMITED`, not a fabricated package pass.

The docs baseline is older than current dev. Rebase/integrate the selected worktree
carefully before production work, preserving user edits; verify required Phase 1
behavior after it lands. This spec does not implement #79–#88.

## 10. Verification and performance

Write scenarios and failure expectations before implementation. Use real processes,
actual Seatbelt and a temporary `RUSHDINO_HOME`; never use operator credentials. Reuse
the current H02/lifetime harness for M0 and production `build_app`/CLI/desktop seams for
M1. Do not mock membership, filesystem/network effects or process termination.

| Coverage | Required result | Owner |
| --- | --- | --- |
| L11/L13/L14 resource portion, H02 confinement fixtures | Allowed build works; outside resources, inherited authority and ambient delegation denied | S01 |
| L01/L02/L06/L07/L08/L10 membership/control portion | Membership and confinement precede every member's first effect; they survive fork/exec/session changes; atomic control preserves unrelated sentinel | S02 |
| L03/L04/L05/L08/L09/L11/L12 owner/protocol portion | Owner-loss adoption without false member or miss; launch race recovery; no replay or false cleanup success | S03 |
| L14 packaging and all qualified scenarios | Same boundary in supported signed package; useful host-tool execution and retained evidence | S04, #92 |
| All L01–L14 and parent A05/A07/A08/A15/A29 | Same guarantees through production admission, receipts, stop and recovery | #98/#99/#105/#107 |

Add launch fault points before/after intent, membership, spawn and receipt; output flood;
closed descriptors; malformed/oversized IPC; disk full; stale/cross-task handles; server
and Supervisor SIGKILL; simultaneous death; fork storms; spawn session/group flags;
sleep/resume and wall-clock changes. An unrelated sentinel must remain alive/unchanged.
Keep failed evidence. Rescue cleanup by the outer harness is separate from the measured
backend and cannot satisfy an acceptance condition.

S01 must include an overbroad selected project root containing synthetic credentials
and Supervisor journal/control paths; protected exclusions must still deny root and
child access, including renamed/symlinked ancestors. Keeping all fixture secrets
outside allowed roots would not test this invariant.

The S02 fixture must attempt an immediate marker write at the first user-code step of
the root and every creation variant, racing observation and stop. Prove registration
is enforced before that step through the native primitive's semantics and trusted
membership evidence; a child self-report, later discovery or a clean final snapshot
is insufficient. A successful write is acceptable only inside already established
membership and grants. If ordering cannot be established, classify it unproven/NO-GO,
not PASS because eventual cleanup succeeded.

Artifact bundle: exact revision/source and binary hashes, host/SDK/backend/signing and
policy versions, effective grants without secrets, declared timing limits, launch/control
timeline, identities, output/diff digests, external effect observations, cleanup result,
checksums and a replay command. Record `PASS`, `NO-GO` or `HARNESS_LIMITED` per scenario.
No single successful fixture proves a universal kernel property; combine primary-source
primitive reasoning with adversarial execution evidence.

S04 benchmarks direct fixture execution, Seatbelt-only and Seatbelt+Supervisor on the
same host/configuration. Record at least 30 warm launches and 5 fresh-helper launches,
p50/p95 latency, helper idle/busy RSS, CPU, log throughput, wall time of offline build/test
and stop latency at one task and two concurrent tasks. Separate toolchain caches from
helper startup. Initial review budgets: p95 added warm-launch latency <=100 ms, idle
RSS <=30 MiB per task Supervisor, and <=10% median overhead on a >=10-second offline
build. These are engineering targets; a miss requires an explicit tuning/target decision
before release and cannot be “fixed” by widening permissions or relaxing cleanup.

Production checks: cargo check/clippy with warnings denied/test for the workspace,
touched-file formatting, Swift tests when changed and packaged smoke. Documentation-only
work checks links, requirement coverage and acyclic dependencies; it does not claim a
new runtime pass.

## 11. Delivery gates and non-goals

S01 and S02 can begin as bounded validation. S03 requires positive S01/S02 evidence;
S04 requires positive S03 evidence. #92 consumes all four results without depending on
the M1 production tickets that it blocks. A closed validation ticket with NO-GO does
not unblock a consumer. S02 must stop at a documented lack of a viable primitive rather
than repeatedly implementing known group/PID/watchdog variants.

Production ownership stays with #98, #99, #105, #106 and #107. The new tickets are M0
validation slices, not duplicate implementation backlogs. Existing #93–#120 milestone
gates remain in force. The user selected native Seatbelt plus Supervisor; weakening
the lifetime contract is a separate decision and is not inferred from that selection.

Out of scope: VM/container/remote execution, Linux, root or system-extension installs,
new entitlements, a restricted no-fork tool catalog, M5 background service enablement,
new agent scopes, PTYs, rollback of completed effects, redesigning Plan/Playbook,
automatic replay of uncertain work, or a promise that all macOS configurations work.

## Owner-loss decision (2026-09-26)

Operator decision after the #141 follow-up: RushDino does **not** require a bounded kill after server/Supervisor death. Reason: no unprivileged in-scope macOS 26 primitive kills a process set on owner death (XNU review in #141); only launchd survives combined loss, and no native macOS agent tool provides this guarantee.

- Owner loss (server, Supervisor, or both) is not a stop trigger. The execution continues under its Seatbelt policy and task deadline.
- If only the server dies, the Supervisor keeps running and enforcing deadlines; the restarted server re-authenticates and adopts.
- After combined loss, the next start adopts every still-running domain via its persisted domain label and continues managing it (output, deadline, cancel). Expired deadlines and pending cancels are enforced at adoption. Nothing is enforced while no RushDino process runs.
- Output goes to domain-private files so adoption can resume it.
- Unchanged: membership before first effect, identity-safe stop, explicit stop ≤5 s, no replay of pending intents, no revival of stopping domains, `unconfirmed` + holds when evidence is absent.
- No launchd agent, background service or entitlement is added by this decision.
- This decision supersedes every earlier owner-death bound or owner-failure shutdown requirement in this spec, the lifetime addendum and #141–#143.
