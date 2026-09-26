# Headless command interface and bounded JEV execution

Status: approved specification, staged implementation

Current execution gate: M0 is blocked by H02 confinement/lifetime validation.
See [implementation progress](implementation-progress.md) and [H02 evidence](validation/h02/decision.md).
The [process lifetime addendum](process-lifetime-spec.md) defines the H02
follow-up contract and acceptance scenarios. The user selected Seatbelt plus a
separate Supervisor; the [implementation spec](../seatbelt-supervisor/spec.md) and
[research](../seatbelt-supervisor/research.md) define that direction. The native
lifetime primitive remains unqualified; the selected architecture is not an M0 pass.

Decision: [ADR 0006](../../docs/adr/0006-headless-runtime-and-agent-command-interface.md), accepted.
Baseline inspected: merged `dev` commit `abaa491604c7e2341308c88e649a24f9e42d507f`
(PR #89). The original specification was published at `b20acd0`; the implementation
facts below have been refreshed against the merged baseline.
The ADR defines product decisions. This spec defines implementation contracts and gates;
proposed identifiers below are not claims that those interfaces already exist.

## 1. Problem and intended outcome

RushDino's agent currently returns to the reasoning model between many small tool
operations. Large intermediate outputs consume conversation context. Operators also
need agent-created Plans and Playbooks to follow the same rules as desktop actions.

Provide one documented command contract through CLI and structured adapters. Let the
RushDino agent compose operations in short scripts. Let JEV choose subsequent actions
from registered commands and immutable task-specific candidates within a granted task.
Keep execution, authorization, budgets, persistence, and completion checks in code.

Delivery order is coding execution, then Plan/Playbook authoring and coordination,
then other capability scopes. Independent background service operation is a separate
delivery gate. The desktop stays the operator surface throughout.

The initial acceptance workload is: locate code, edit it, run build/tests, inspect
failures, revise, and produce an inspectable diff and verification artifacts. Evaluate
existing tools, scripts alone, and scripts with JEV using the same tasks and models.

## 2. User stories

1. As an operator, I want to assign a coding task to a project, so that changes stay attached to the right files and conversation.
2. As a RushDino agent, I want to discover command groups and their documented effects, so that I can choose suitable actions without loading every command into context.
3. As a RushDino agent, I want CLI and structured calls to produce equivalent outcomes, so that my execution method does not change domain behavior.
4. As a RushDino agent, I want to compose reads, edits, and checks in one script, so that routine steps do not require repeated reasoning turns.
5. As a RushDino agent, I want to retrieve only selected results while retaining full available evidence, so that I can work with a bounded context.
6. As an operator, I want failures and truncated output to remain visible, so that a short result cannot conceal an unsuccessful step.
7. As a RushDino agent, I want to continue interacting with a long-running process, so that builds and development servers can outlive one command call.
8. As an operator, I want to cancel a task and its active processes, so that stopping work actually stops its effects.
9. As an operator, I want a task to operate automatically within granted project access, so that ordinary edits do not prompt repeatedly.
10. As an operator, I want requests for additional access to identify the resource and effect, so that I can make a concrete permission decision.
11. As an operator, I want pending decisions to survive a disconnected desktop session, so that reconnecting does not lose control of the task.
12. As a RushDino agent, I want failed scripts to report completed and uncertain steps, so that I can recover without repeating effects blindly.
13. As an operator, I want isolated code changes to integrate without overwriting my edits, so that concurrent work is preserved.
14. As a RushDino agent, I want JEV to choose from documented commands and my task-specific proposals, so that familiar next steps can run without another reasoning turn.
15. As an operator, I want JEV decisions tied to the state and evidence they used, so that I can inspect an incorrect choice.
16. As a RushDino agent, I want control returned when a choice is uncertain, evidence is missing, or an unfamiliar failure occurs, so that I can reason about the new situation.
17. As an operator, I want autonomous execution to stop at its limits or when it stops making progress, so that it cannot loop indefinitely.
18. As an operator, I want a restart to distinguish interrupted work from confirmed results, so that uncertain actions are not automatically repeated.
19. As a PM, I want to create and revise Plans through the command interface, so that I can coordinate project work while preserving required Stages and Gates.
20. As a PM, I want version conflicts and restricted Plan changes reported explicitly, so that I can re-plan or request the appropriate decision.
21. As a PM, I want to draft and revise Playbooks with a visible diff, so that reusable processes can be prepared before publication.
22. As an operator, I want Playbook publication to preserve pinned versions, so that changing a process does not change existing Runs unexpectedly.
23. As an operator, I want command and decision activity visible in desktop traces, so that a composed call remains inspectable.
24. As an operator, I want total reasoning and JEV cost measured together, so that I can judge whether the new approach improves execution.
25. As an operator, I want to enable background operation explicitly, so that accepted work can continue when I close the app.
26. As an operator, I want desktop and service startup to share one execution owner, so that a Plan cannot be dispatched twice.
27. As a maintainer, I want repeatable E2E artifacts for success and failure cases, so that implementation and recovery behavior can be verified independently.
28. As an operator, I want unavailable capabilities identified accurately, so that an agent does not attempt commands that have only been planned.

## 3. Existing seams and required changes

| Existing location | Verified behavior and implementation implication |
| --- | --- |
| `crates/agent/src/tool_registry.rs`, `react_loop.rs`, `engine_deps.rs` | Tool registration, definitions, dispatch, and conversation output already exist. Register a compact command tool here; preserve the existing reasoning loop and provider abstraction. |
| `crates/agent/src/system_broker.rs`, `crates/server/src/system_broker.rs` | Broker separates agent-facing calls from server execution. Extend this seam; current shell execution launches `sh -c` on the host and is not proof of enforced project isolation. |
| `crates/agent/src/tools/file_read.rs`, `file_write.rs`, `file_edit.rs`, `glob_search.rs`, `grep_search.rs` | Existing file behaviors are reusable. Extract cohesive file operations where necessary so both adapters use the same implementation and strengthened grant checks. |
| `crates/security/src/policy/`, `validation.rs` | Policy types and path validation exist. Parsing a policy or canonicalizing a path does not enforce subprocess confinement or eliminate path races. |
| `crates/cli/src/api_client.rs`, `crates/server/src/middleware.rs` | CLI loads operator credentials and signs requests; middleware can also run with HMAC disabled. Add distinct task authentication and never give an agent the operator secret. |
| `crates/server/src/approval_gate.rs`, `ws.rs` | Approvals currently use in-memory channels and session ownership; disconnect rejects pending requests. Durable command approvals require persisted owner/context and session-independent resolution. |
| `crates/common/src/jev.rs` | Existing client handles Noul responses for memory. Extend typed responses for Choice and preserve usage/model metadata; do not change memory-selection semantics incidentally. |
| `crates/server/src/orchestration/plan_service.rs`, `crates/server/src/orchestration/plans_api.rs`, `crates/agent/src/tools/plan.rs` | Existing Plan receipts, immutable graph revisions, scheduler, and budget ledger remain authoritative. The tool supports `nodes`, `node_attempts`, and cursor-based `events` as well as list/get and full-graph revisions; delegated callers are still rejected. Reuse these domain reads in the command adapter. |
| `crates/server/src/routes/projects.rs`, `crates/common/migrations/20260926042422_projects.sql`, `crates/common/migrations/20260926042423_project_folders.sql` | Project folders and Plan associations exist. There is no persisted project-to-conversation/PM binding yet. Establish the minimum authenticated association in M1; folder registration alone must not create an execution grant. |
| `crates/server/src/routes/runs.rs`, `crates/agent/src/runtime/` | Assistant-run status, abort, and bounded wait exist. Link command tasks to those runs; a command execution ID is a separate entity. |
| `macos/Sources/RushDinoCore/ChatSocket.swift`, `macos/Sources/RushDinoMac/Views/ToolStepsView.swift` | Desktop already displays tool starts/results and approval responses. Extend additive events and artifact access for nested commands and JEV decisions. |
| `macos/Sources/RushDinoCore/APIClient.swift`, `macos/Sources/RushDinoMac/Views/PlansView.swift` | Existing Plan UI uses full-graph `revise` and fixed graph/action models. Keep its wire behavior compatible while introducing patch commands, or migrate the consumer in the same milestone. |
| `crates/server/tests/support/mod.rs` | Production `build_app`, actual migrations, fixture credentials, and isolated runtime homes are the highest existing integration seam. Reuse for CLI/HTTP/WS E2E. |

Accepted ADRs describe some behavior ahead of implementation. PM authority, Plan patch
compilation, Playbook storage/Gates, and the general span store must be verified and
implemented as prerequisites of their milestones, not assumed to exist because an ADR
names them. See [ADRs 0001](../../docs/adr/0001-main-delegates-to-project-pm.md),
[0002](../../docs/adr/0002-plans-are-dynamic-playbooks-are-constraints.md),
[0003](../../docs/adr/0003-local-span-store-for-tracing.md), and
[0005](../../docs/adr/0005-cache-stable-prompts-and-epoch-updates.md).

## 4. Domain and module boundaries

An execution task is a bounded unit of command work owned by an authenticated project
conversation and assistant run. It can be direct project Activity without creating a
Plan. A Plan Run remains the domain entity in `CONTEXT.md`; avoid naming a process or
script session a Plan Run.

| Identity | Meaning |
| --- | --- |
| `taskId` | Objective, grant, finite limits, candidate set, and autonomous controller state. |
| `requestId` | Caller retry identity for one logical command admission within a task. |
| `invocationId` | Durable admitted command attempt and receipt. |
| `executionId` | Script, process, or autonomous task execution with lifecycle and output. |
| `sessionId` | Interactive process input/output session; distinct from a chat session. |
| `artifactId` | Immutable content with ownership, hash, and retention metadata. |
| `decisionId` | One JEV evaluation and the state/candidates used. |
| `spanId` | Trace identity linking an operation or decision to its parent. |

Place serialized command contracts and envelopes in a small `commands` module under
`crates/common`. Put admission, task execution, process ownership, receipts, artifacts,
and JEV scheduling in `crates/server/src/commands/`, split by concern. Put grants and
resource enforcement under `crates/security`. Extend `SystemBroker` with a typed command
call and trusted context. The agent-side command tool remains an adapter.

Domain handlers call existing modules directly. Do not route internal calls through
HTTP or invoke the CLI from the structured adapter. The CLI and HTTP routes deserialize
the same contract and call the same admission path. Avoid generic abstractions beyond
the actual CLI, structured tool, and desktop consumers.

Use a separate supervised worker process for script evaluation. A JS engine failure
must not take down the Axum process. Start with a constrained ECMAScript async script
contract. QuickJS is the initial engine candidate; M0 must validate the binding,
packaging, resource limits, and host-call bridge before production code depends on it.
The engine's limits complement OS confinement and supervisor termination. QuickJS
documents memory/stack limits and interruption facilities in its
[engine documentation](https://bellard.org/quickjs/quickjs.pdf).

## 5. Catalog and command contract

All 19 scopes in ADR 0006 retain their defined ownership. The executable first catalog
is `catalog`, `files`, `workspace`, `exec`, `execution`, `artifact`, the core `approval`
path, and read-only `system` diagnostics. Subsequent milestones add `project`, `plan`,
and `playbook`, followed by remaining scopes. Reserved scopes may be documented but
must never be returned as executable candidates.

The [command contract appendix](command-contracts.md) specifies first-delivery
commands, arguments, outcomes, resource checks, and later domain commands.

Each contract has canonical dotted ID; integer contract version; owning scope;
purpose; positive/negative usage examples; closed input/output JSON schemas;
effects; capability requirements; resource selectors; state dependencies;
preconditions; approval rule; retry/recovery semantics; completion signals; artifact
policy; availability. A scope index includes neighboring scopes and routing examples.

Store semantic documentation alongside the command implementation and generate CLI
help, catalog responses, and JEV descriptions from that source. Validate at build/test
time that every registered handler has a contract and every executable contract has a
handler. A schema hash and catalog version identify the exact compiled registry.

Pin contract versions and semantic descriptions for the task's Epoch. Availability,
current grants, revocation, and preconditions remain live checks. A security revocation
wins over a pinned description. Never silently reinterpret an invocation under a newer
contract; incompatible versions return `unsupported_contract_version`.

## 6. Adapters and wire behavior

### Request and result

The version-1 request contains `protocolVersion`, `commandId`, `contractVersion`,
`requestId`, and `arguments`. Task routing may include `taskId`, but the runtime verifies
it against the authenticated principal. Owner, role, grant, run attribution, and parent
span are obtained from the transport or broker context; model fields cannot set them.

The result contains `protocolVersion`, canonical command ID/version, request and
invocation IDs, optional execution ID, `status`, `data`, `error`, `artifacts`,
`operationOutcomes`, `truncated`, `replayed`, event cursor, and trace correlation.
Errors have stable `code`, bounded human-readable `message`, structured `details`,
and a recovery category: correct input, inspect state, request permission, wait,
return to reasoning, or stop. No arbitrary message instructs automatic retry.

Admission status is `succeeded`, `accepted`, `awaiting_approval`, `failed`, or `unknown`.
An accepted command references execution lifecycle state in section 9. `partial` is
an outcome flag with per-operation evidence, not permission to repeat the script.
Preserve process exit code/signal independently of command transport success.

### HTTP and internal calls

Add versioned routes: `GET /api/commands/v1/catalog`,
`GET /api/commands/v1/catalog/:command_id`, and `POST /api/commands/v1/invoke`.
Add `POST /api/commands/v1/tasks` for authenticated initial task admission and
`GET /api/commands/v1/receipts/:request_id` for response-loss recovery. Receipt lookup
uses the caller's task binding, or an operator-validated `taskId`; without a task ID,
an operator may look up only its own initial-admission receipt.
Execution observation and control use the registered `execution.*` commands; do not
create a second lifecycle implementation. Existing run routes retain their meaning.

HTTP returns 200 for completed calls, 202 for admitted pending work/approval, 400 for
schema errors, 401 for invalid authentication, 403 for denied authority, 404 for
unavailable or inaccessible resources, 409 for version/identity conflicts, 413 for
oversize input, and 503 for a required unavailable execution backend. Once admitted,
a failed process is an execution outcome, not an HTTP gateway failure. Return the same
typed error envelope whenever a valid request can be identified.

The structured agent tool is `command`, with the stable envelope schema and compact
discovery guidance. It can invoke `exec.script` and `exec.task`. It receives only the
bounded result; child outputs remain in runtime storage unless explicitly selected.
Each command-enabled task's legacy file/shell paths must use the same grant-aware
handlers or be unavailable; keeping an unrestricted legacy path is not allowed.

### CLI

Use `rushdino <scope> <action>`; nested action segments become additional CLI words.
Provide `--json`, `--args-file`, `--request-id`, `--task-id`, and command-specific typed flags.
JSON fields use camelCase; CLI flags use kebab-case. Reject conflicting argument
sources. Parse argument files locally and send their content, never instruct the
server to read an arbitrary caller-selected path.

Machine stdout contains one result envelope; diagnostics go to stderr. Exit 0 means
completed success; 2 invalid invocation; 3 authority/approval refusal; 4 state or
request conflict; 5 execution failure; 6 pending after a bounded wait; 7 unavailable
transport/backend or unknown outcome. Results preserve the more specific error code.
Generate a missing request ID before any network send and atomically persist it in a
caller-local request journal with command/version and payload digest. Print it to
diagnostic stderr before sending; never persist credentials. Operator journals use
the operator runtime home; task-mode journals use the task's private granted storage.
Transport failure reports the same ID and an unknown outcome. Retry/receipt lookup
uses that ID and original payload; the CLI never silently retries a mutation with a
new ID. Repeating a command without a retry ID is explicitly a new operation.

Task-mode CLI uses a supervisor-issued scoped credential/channel and cannot fall back
to operator credentials when it expires or fails. Operator CLI retains explicit
operator authentication. Nested agent invocations must keep task mode even if they
change environment variables or invoke the binary by another path; OS confinement
prevents access to the operator credential source and control endpoints.

## 7. Task authority and resource enforcement

A trusted admission path binds an existing assistant run to a project conversation,
selected workspace roots, capability grant, deadline, and budget. Reuse the existing
run queue. A new `exec.task` remains under this run; submitting a task never grants
project access simply because the caller named a project ID.

Initial admission has two paths into one domain operation. The structured tool derives
its existing assistant run and conversation from the broker context, then verifies the
persisted project association. An operator CLI invokes `exec.task` without `--task-id`
through the task-admission route, supplying authenticated project/conversation
selection, objective, checks, candidates, and limits. The server validates ownership,
creates an assistant run through the existing queue, and binds a task to it; the
caller does not supply a role, grant, or arbitrary run ID. Admission does not also
start an unrelated chat-model loop. The requested execution mode determines whether
the task controller proceeds or returns a reasoning packet through the normal agent
engine under that same queued run.

In an agent run, first-use command admission may create its task context using the
run's objective, configured project grant, and limits; later calls reuse that context.
`exec.task` activates its autonomous controller with checks/candidates and cannot
replace an active controller or create a fresh budget. An operator can join an
existing task with `--task-id` after ownership validation. Task credentials can never
invoke initial operator admission. Initial admission is deduplicated by authenticated
principal and request ID, with its payload digest, task ID, and run ID committed in
one transaction. A lost admission response therefore cannot create another run.

Persist grants with owner/project/run, capabilities, filesystem modes, allowed process
environment, network policy, credential references, execution limits, expiry,
revocation state, and a version. Delegation intersects child authority with the parent
grant and subtracts allocated budget; it cannot enlarge either. Denial/revocation
overrides documentation and JEV choices.

Task authentication uses a short-lived opaque token scoped to command routes and its
task, stored as a hash. The supervisor supplies it through an inherited private
channel to the worker/CLI, never as an operator secret or a command argument. Validate
task lifetime and revocation on every call. The authenticated principal is a tagged
operator or task principal; domain code does not infer role from possession of a
project ID. Agents cannot resolve approvals or modify their own grant.

M1 adds the minimum project-conversation association before accepting coding tasks:
nullable `conversations.project_id` for existing history, assigned by an authenticated
operator route when creating a project conversation. Do not relabel existing desktop
or historical conversations automatically. Desktop project selection creates/opens the
associated conversation and supplies a server-verified project context when admitting
its assistant run. A command task's project must match that persisted association.
Full Main-to-PM routing and PM-specific Plan privileges remain M3 prerequisites.

Command execution requires authenticated admission even if the old general HTTP
configuration has HMAC disabled. Reject operator creation of command tasks without
verified operator authentication. Command invocation routes accept either a task token
or an authenticated operator with an explicit validated task binding; both derive a
trusted context before entering the same checks. Initial admission requires operator
authentication or a broker call bound to an authenticated assistant run. Approval
resolution always requires the authenticated operator. Task tokens authorize neither.
Legacy administrative routes never accept task tokens. Agent process networking must not reach
unauthenticated operator APIs, local credential agents, or unrelated local sockets.

Default scope is read/write/execute within selected project roots, a private task
temporary directory, and explicit read-only runtime/toolchain paths. Network, other
paths, and secrets require grants. Sanitize environment, isolate HOME/cache/config
locations, and prevent child access to RushDino credentials, user keychains, unrelated
processes, and privilege escalation. A project registered with a root containing
operator state cannot override these exclusions.

Enforce filesystem and network access for descendants, not just the first program.
Canonicalize roots and use race-resistant descriptor-relative operations for file
handlers; reject escapes through symlinks and unexpected mount/path changes. A shell
string is accepted only as an argument to an explicitly selected shell executable;
`exec.process` itself takes argv and does not perform implicit shell interpolation.

M0 must qualify the selected Seatbelt resource backend and separate Supervisor's
native lifetime mechanism. It must support local
host tools under these boundaries, supervisor-only control access, and descendant
cleanup. Unsupported hosts return `sandbox_unavailable`. No configuration fallback
may silently convert this interface into unrestricted host execution. Linux backend
support is a later capability unless a verified implementation is available.

## 8. Script and autonomous-task semantics

### Script contract

An invocation evaluates UTF-8 source as a fresh async ECMAScript function with JSON
input. Its host API is `rd.call(commandId, arguments)`, `rd.emit(value)`, and immutable
context metadata needed for attribution. `rd.call` returns the typed command result.
No ambient filesystem, network, Node modules, environment, provider credentials, or
operator API is exposed. Shell/Python/Node operations go through `exec.process`.

Scripts may use variables, loops, branching, and bounded concurrency. All host calls
inherit the parent task and have supervisor-assigned child request identities. An
explicit retry must reuse a previous operation handle; rerunning a whole script is a
new execution, not a receipt replay. Nested `exec.script`/`exec.task` calls from a script
are rejected in version 1. This limits recursive admission without restricting normal
process or file calls.

Store source, source hash, input, and contract versions as scoped artifacts before
execution. Source is immutable for an admitted execution. Reject oversized source
before launch. Pending host-call promises are tracked by the supervisor; final script
completion waits for them within the task deadline. A process deliberately started
in session mode returns a durable handle and may remain active under the same task
until cancelled or expired. Returning from a script never makes a process unowned.

Script-selected output plus mandatory outcomes form the result. Every child failure
remains visible even if script code catches it. A script may finish normally after
handling a failed test, but the runtime reports that failed child and its recovery;
script completion alone is not evidence that the coding task passed its tests.

The controller returns evidence ready for verification rather than declaring semantic
task completion from a JEV choice. Mandatory executable checks are fixed at admission
and tied to the final workspace snapshot; edits after a check invalidate that evidence.
Changing criteria requires the existing operator decision path. Natural-language
criteria require the independent verification path, with provenance recorded; when
that path is unavailable, return to the agent/operator and do not mark the objective
verified. Process success, script success, and verified task success are distinct.

Represent each admitted check by an immutable ID, criterion reference, command/argv
and arguments digest, expected observable result, and verifier kind (deterministic or
independent semantic assessment). Store check definitions as protected artifacts.
Evidence records bind check ID, criteria version, command identity, workspace snapshot
digest, invocation/result/artifact IDs, evaluator identity, and timestamps. An exit
code from an unrelated or earlier process is not a matching check result.

`execution.verify` requests verification of a task at an expected state version; it
accepts no caller-supplied pass/fail verdict. Stop ordinary task admissions, settle or
cancel its still-active processes, and create an immutable workspace snapshot. Execute
the pinned checks against that snapshot with read-only source and separately granted
build/output paths. The runtime records the evidence; semantic assessment uses a
separately attributed Verifier with fresh context and no task execution authority.
If that verifier is unavailable, return `awaiting_agent` with `verification_unavailable`.
M1 can complete coding fixtures whose criteria are fully deterministic; it does not
claim independent semantic verification before the Verifier prerequisite is delivered.

On complete passing evidence and an unchanged target snapshot, transition
`verifying -> succeeded` atomically with the verification receipt. Failed checks,
incomplete evidence, or a changed target transition to `awaiting_agent` with evidence;
expired budgets stop the task. JEV may propose requesting verification but cannot set
the verdict. Success identifies the exact verified snapshot and preserves earlier
failed attempts. Returning final prose alone does not terminalize the task.

### Task and JEV controller

`exec.task` accepts an objective, observable completion criteria, initial immutable
candidate definitions, and requested limits within the current grant. It returns an
execution handle. The controller owns the candidate set and state revisions. Candidate
registration is task-local and never edits shared command documentation.

Each candidate identifies a command with validated arguments or an immutable script
artifact, its resource targets, preconditions, expected effects, and completion
evidence. Candidate text is untrusted input. Runtime-built candidates bind known
targets from observed state; ambiguous free-form arguments return to the reasoning
agent. Do not take raw shell or code text from a JEV answer.

At each semantic decision point:

1. Refresh authoritative state and remaining budget; settle completed operations.
2. Resolve relevant scopes using known IDs/routing rules. Use JEV scope selection only
   if necessary. Retrieve a bounded shortlist of contracts and current candidates.
3. Exclude unavailable, unauthorized, structurally invalid, or unsatisfied candidates.
   Keep explicit no-match, insufficient-evidence, and return-to-agent choices.
4. Capture a decision snapshot and reserve the inference budget, then request a typed
   Choice. Independent questions over the same state may share one request.
5. Validate the response and calibrated selection policy. Recheck grant version,
   referenced resource versions/digests, and deadline immediately before admission.
6. Execute the selected command through the ordinary admission path. Persist result,
   artifacts, usage, progress fingerprint, and new state revision.
7. Continue within limits; return to reasoning for uncertain/no-match decisions,
   missing evidence, novel failures, stale choices that cannot be refreshed, or JEV
   unavailability. Never reset the parent budget on fallback.

Familiar failed checks may select an evidence-reading action. New code, new Plan
structures, and novel recovery content are produced by the reasoning agent. Deterministic
wait/status handling stays in code; it does not require repeated JEV calls.

Extend `JevClient` with a typed selection result that preserves chosen option,
distribution, confidence, resolved model, and usage. Validate answer type, option
membership, finite bounded probabilities, and distribution consistency. TypeSafe
documents these response fields in its [API reference](https://docs.typesafe.ai/api)
and [Choice contract](https://docs.typesafe.ai/primitives/choice).

Return malformed responses, missing usage, service errors, and timeout as explicit
outcomes. Unknown billable usage retains a conservative reservation; it is never
recorded as zero. Retry only transient provider failures within the reserved deadline
and budget; do not retry failed command side effects under the provider retry policy.

Use observe-only JEV mode until a calibration artifact exists for the deployed model,
contract set, and selection policy. Then allow automatic decisions for the validated
cohort. Confidence is a selection signal, not a permission or task-quality proof;
see [TypeSafe confidence](https://docs.typesafe.ai/confidence). Do not reuse memory
ranking's numeric threshold for execution decisions.

Fallback returns a packet with objective, current state revision, completed/failed/
unknown invocation IDs, bounded evidence, remaining grants/budget, and a reason code.
`execution.resume` accepts new candidates under the same task and an expected state
version; completed/unknown effects are never automatically replayed.

## 9. State, limits, recovery, and cancellation

Execution lifecycle: `queued`, `running`, `awaiting_approval`, `awaiting_agent`, `verifying`,
`cancel_requested`, then `succeeded`, `failed`, `cancelled`, `expired`, or `unknown`.
Use guarded version transitions. `verifying` applies to task executions, not ordinary
processes. An observation timeout leaves lifecycle unchanged;
it is distinct from an execution deadline expiring.

`unknown` means an external effect cannot be determined after interruption. It blocks
automatic replay and leaves associated reservations conservative. Resolution records
evidence and an explicit disposition; it does not rewrite old events. For Plan-backed
actions, use the Plan scheduler's existing attempt-settlement rules.

`execution.reconcile` is available only to the authenticated operator or trusted
supervisor, with execution ID, expected version, evidence references, and disposition.
For an unknown child, it may record confirmed success, confirmed failure/stoppage, or
abandoned outcome. Validate available supervisor/process identity and effect evidence;
an unsupported success claim is rejected. Append reconciliation evidence, retain the
original uncertainty history, and never launch the operation again as reconciliation.
An abandoned outcome becomes failed with an explicit `abandoned_unknown` outcome.

Release process slots only after confirmed termination. Settle known cost normally;
unknown billable usage remains reserved or is conservatively charged at the reserved
bound, with its estimation label, never silently converted to zero. Keep the task
blocked while any owned process may still act. Once children are settled/stopped, an
interrupted task returns to `awaiting_agent` for explicit continuation or cancellation.
Reconciled process success does not establish verified task success.

Initial configurable engineering defaults, subject to M0 validation: at most 2 active
processes per task, 64 command admissions and 16 JEV decisions per autonomous segment,
30 minutes total task deadline, 5 minutes per ordinary process, and 30 seconds per
wait call. Limits may be reduced by parent grants. Extending a task requires explicit
authority and keeps consumed usage. Long-lived sessions have an explicit expiry no
later than the task deadline. Polling calls have bounded response/rate limits and do
not count as meaningful progress merely because a timestamp changed.

Stop after three repeated semantic choices with the same meaningful state fingerprint
and no new evidence or effect. Returning a no-progress packet does not replenish
limits; after returning to the agent, new candidates require a fresh state/version
check. A genuinely running process may be polled until its deadline without invoking
this semantic-loop detector.

Default inline result cap: 32 KiB; page size 50, maximum 100; script source 64 KiB;
script memory 64 MiB; continuous script CPU allowance 10 seconds excluding awaited
host work; artifact 20 MiB; aggregate task artifacts 200 MiB. Report byte truncation,
original size when known, and artifact handles. Supervisor enforces wall-clock and
memory limits independently of cooperative JS callbacks. Validate usable limits in M0.

Cancellation stops new admissions, requests termination of the script/process tree,
closes sessions, and settles known outcomes. After a short bounded termination grace,
force-stop remaining owned descendants; report cleanup failure rather than claiming
cancelled while an owned process can still mutate state. Parent-run abort uses this
same path. Completed effects are preserved. Cancelling a process is not a Plan cancel.

Persist intent before launch and receipt before returning success. On restart, reattach
only to a verifiably owned live supervisor/process identity; PID alone is insufficient.
Otherwise mark interrupted execution unknown or confirmed stopped as evidence allows.
Never replay an admitted launch simply because its response was lost. Revoke old
worker credentials; require renewed authenticated bindings for recovered work.

## 10. Files, workspaces, artifacts, and partial effects

File writes require an expected content digest or an explicit create-if-absent
condition. Patches use exact old/new text against that digest, with explicit match
cardinality. Return `content_conflict` without mutation on stale content. Implement
atomic replacement for one file. A multi-file operation records each effect and
cannot claim atomicity across crashes. Check identity/digest at application, not only
when generating the patch.

`workspace.isolate` creates a disposable project workspace under a runtime-managed
location and records its base manifest. Git projects may use a worktree, but its shared
repository metadata must be protected and operator Git hooks/config must not execute
with broader authority. Preserve a manifest of selected user changes if the starting
checkout is dirty; fail explicitly if a supported snapshot cannot be formed.

`workspace.integrate` applies only the selected diff after checking target digests
against the recorded base. It does not reset, clean, commit, or push the target. On
concurrent edits, return conflicts and leave conflicting paths unchanged. Journal
multi-file integration and expose any applied prefix after interruption. Keep the
isolated workspace/artifacts until integration is settled or retention allows cleanup.

Artifacts are immutable bytes with SHA-256, MIME type, owner/project/task, producing
invocation, size, timestamps, truncation metadata, and expiry. Use opaque IDs; reads
validate scope and never accept raw server filesystem paths. Write temporary bytes,
fsync/rename, then commit metadata; sweep orphans safely after interruption. Logs are
redacted before persistent exposure. Default retention follows the span/issue retention
policy in ADR 0003; open recovery and Issue references prevent premature deletion.

## 11. Persistence, approvals, and trace integration

Use SQLite through the existing pool and runtime queries with bound parameters.
The schema starts at `crates/common/migrations/20260925172557_baseline.sql`.
Name new migrations `<UTC YYYYMMDDHHMMSS>_description.sql`, following the current
`sqlx migrate add` convention and repository instructions; use one semantic change
per file and never edit a merged migration. Existing Plan persistence uses `works`,
`work_*`, and `workflow_*` tables, including `work_command_receipts`, `work_events`,
`workflow_revisions`, and `workflow_attempts`; extend their current domain contracts.
`db::open_and_migrate` backs up and rebuilds pre-baseline databases. Headless schema
changes are additive upgrades of the supported baseline; preservation tests must
start from that baseline and must not claim an in-place conversion of older schemas.

| New/extended logical record | Minimum content and invariant |
| --- | --- |
| Conversation project association | Nullable project foreign key for existing history; new project conversation bound through authenticated creation. Task/run checks use the persisted association. |
| Command task | Project/conversation/assistant-run links, objective/criteria, state/version, limits, consumed/reserved usage, grant reference, catalog/Epoch versions. |
| Task grant and credential | Scope/effects/resource policy, owner, expiry/revocation/version; token digest only; separately protected secret references. |
| Initial task admission | Authenticated caller and request ID with unique constraint, payload digest, created run/task IDs, and admission receipt, committed together. |
| Command invocation/receipt | Task, request identity, canonical command/version, payload digest, parent execution/span, admission state, result/error/artifact refs; unique `(task, requestId)`. |
| Command execution/session | Kind, lifecycle/version, parent links, source/input refs, supervisor boot identity, process identity, output cursor, deadlines, partial/unknown metadata. |
| Task candidate and decision | Immutable candidate versions, selected contract/script hashes, decision state ref, choice/distribution, resolved JEV model, policy version, usage and fallback reason. |
| Task verification | Immutable check definitions and criteria version, workspace snapshot digest, evaluator identity, check invocation/evidence references, result and verification receipt. |
| Execution reconciliation | Execution/version, authenticated resolver, disposition, process/effect evidence, cost treatment, and appended outcome history; never a new launch. |
| Command budget entries | Unique reservation/settlement identities, operation or decision links, actual/unknown cost and usage; atomic reservation checks under concurrency. |
| Artifact metadata | Opaque identity, hash, scope, provenance, size, storage reference, retention/pins. |
| Approval record | Owner/task/run, exact operation and argument digest, resource/grant versions, requested grant delta if any, state/version, expiry, decision actor/time. |
| Runtime spans | General parent/child span contract from ADR 0003, including command and JEV kinds; avoid a separate unjoinable command trace store. |

Persist a command receipt in the same transaction as a database-only mutation when
possible. For existing Plan operations, share the domain command identity and receipt;
the adapter must recover the same result if it crashes before writing its own index.
For processes/files, separate durable intent from reconciliation of external effects.
Same request ID plus different command/version/arguments returns `request_conflict`.
Concurrent duplicate requests return the same admission/execution and never launch twice.

Connect task budget settlement to the existing assistant/Plan accounting where
applicable. A delegated or Plan-backed reservation has one billable source of truth;
parent aggregation does not charge the child a second time. Charge failed and retried
inference, preserve cache usage, and label missing provider prices or usage unknown.
Once M1 binds a direct coding task to a project conversation, attribute its billable
calls to that project and the global ledger, including later JEV calls. Phase 1
ticket #85 initially attributes only Plan-backed work to projects; task admission
must extend that attribution using the trusted project binding and enforce both
applicable caps. Direct Activity must not evade project limits by avoiding a Plan.

Extend the existing ApprovalGate so persistence owns pending command requests and
channels only notify clients. Disconnect does not deny an admitted command request.
Resolution requires the authenticated operator and checks request version, payload,
grant, resource version, and expiry. Approval grants only the displayed operation or
explicit displayed task-scope delta. Changed payload/state requires renewed validation
and, when materially changed, a new approval. Revocation prevents future admission and
stops active executions whose authority is withdrawn.

Desktop events include command started/result, execution state, artifact available,
JEV decision/fallback, and approval state. Events carry monotonic cursors and parent
IDs; reconnect reads persisted events to avoid gaps/duplicate steps. Use the same
Activity/run presentation and Decisions panel. Show command effects, failed children,
remaining wait, and evidence links; do not require operators to understand internal
JSON or write terminal commands to approve or inspect work.

## 12. Plan/Playbook milestone and remaining scopes

The coding milestone does not grant shell/browser capabilities to existing Plan nodes.
Those nodes currently perform provider content work. Route direct coding Activity
through a project assistant run until an explicit node-executor capability is designed.

Before enabling Plan mutation commands, implement PM role authority from ADR 0001 and
server-enforced Playbook constraints from ADR 0002. Reuse immutable graph revisions,
expected versions, budget reservations, scheduler ownership, and command receipts.
Compile `plan.patch` into a full new revision in one guarded transaction; retain the
old revision. Do not translate arbitrary command execution into an alternative scheduler.

Keep full-graph `revise` supported for existing desktop/tool callers during the M3
migration, but route both full revisions and patches through the same invariant checks.
Once callers migrate, retire any obsolete path completely. The existing `__verify`
attempt checks quoted evidence, but does not establish the separately configured
Verifier from ADR 0003. Implement and verify that role separation before claiming it
as independent verification; do not silently treat current provider reuse as compliance.

Preserve the existing Plan observation capabilities when migrating callers:
`plan.nodes`, `plan.node-attempts`, and `plan.events` wrap the current domain reads.
Node status is revision-scoped; attempt records retain revision IDs; events use an
exclusive cursor with a stable cursor when no newer event exists. Apply command
output bounds and artifact policy even where a legacy read returns larger blobs.
The existing desktop-source Plan tool can access the operator's Plans across
conversations; a task-scoped adapter must separately enforce its project, conversation
and resource grant. A desktop source string must never confer that operator breadth
on a task credential. Preserve the authorized operator path and test the distinction.

Playbook prerequisites: immutable published versions, mutable/versioned drafts,
Stage/Gate/input/criteria validation, draft diffs, publication records, project version
pins, and explicit upgrade proposals. `playbook.publish` remains operator-authorized.
Changes to pinned versions do not affect existing Plans. Draft commands return the
same typed envelopes and receipts as all other state mutations.

Add remaining scopes only with their domain contracts, concrete resource checks, and
E2E evidence. The reserved scope catalog is an expansion map, not authorization to
implement browser/device control or all integrations during coding delivery.

## 13. Background lifecycle milestone

Enable background mode through desktop settings after lifecycle/recovery E2E passes.
Use one service owner per runtime home/database. Desktop first discovers and attaches
to the owning server; ownership transfer requires stopping the old owner before
starting a new one. Retain the existing dispatcher lock. Operator stop cancels or
settles active execution according to its recorded policy before releasing ownership.

Closing the app detaches its client in background mode. Durable approvals wait within
their deadlines. Restart reconstructs tasks, approvals, and unknown holds without
replaying effects. Returning to desktop-managed mode requires an explicit ownership
transfer. Implement supported macOS service packaging and launch behavior only after
the dedicated platform validation gate; remote multi-user hosting is outside scope.

## 14. Milestones and readiness

| Milestone | Deliverable | Exit gate |
| --- | --- | --- |
| M0: technical validation | Bounded prototype decisions for JS worker/binding, macOS confinement, scoped CLI channel, process cleanup, supported toolchain paths, and workable limits. | Store a backend decision artifact plus escape/termination and real coding-fixture evidence. If no backend meets section 7, report the blocker; do not silently weaken the contract. |
| M1: coding interface | Minimal project-conversation association, authenticated initial admission, contract registry, both adapters, task grants, files/workspaces, processes/sessions, artifacts, durable approvals, desktop visibility, scripts, deterministic verification, and reconciliation. | E2E A01–A15, A21, A27–A29; CLI and tool paths use identical checks and an actual contained process. |
| M2: JEV controller | Choice client, candidate/state lifecycle, scope routing, bounded automatic loop, fallback, budgets, decision traces, observe/auto modes. | E2E A16–A20 and measured comparison C0/C1/C2; enable automatic mode only for a validated policy. |
| M3: Plan/Playbook | PM authority and ADR 0002 prerequisites, then domain command adapters. | E2E A22–A24; no domain invariant bypass. |
| M4: expansion | Individually documented remaining scopes. | Equivalent authorization, receipts where relevant, bounded outputs, and scope-specific E2E. |
| M5: background | Desktop attachment, service owner, restart and approval recovery. | E2E A25–A26 on supported packaged macOS runtime. |

`ready-for-agent` authorizes sequential execution starting with M0; it does not mean
unvalidated platform choices are production-ready. Engine/binding/backend selection
is bounded engineering work with explicit acceptance criteria, not an outstanding
product interview. Capture versions and evidence before M1 depends on them.

## 15. External verification and repeatable evidence

Use production `build_app` and actual migrations in a temporary `RUSHDINO_HOME` with
fixture credentials. Start a real HTTP/WS listener for CLI and desktop paths. Use a
small disposable coding repository with a reproducible defect and independently
defined checks. Controlled external provider endpoints may return recorded LLM/JEV
responses at the HTTP seam; do not mock admission, grants, filesystem effects, or the
process supervisor. Live inference evaluation is separate from deterministic replay.

Write the E2E scenarios and expected failures before production implementation. If
isolation testing becomes necessary, enumerate failure modes before code and preserve
the repository's prohibition on adding unit tests after implementation.

| ID | Trigger | Required observable outcome |
| --- | --- | --- |
| A01 | Invoke one command by structured tool and CLI | Equivalent canonical result, effects, ownership, and error semantics. |
| A02 | Discover catalog with restricted grant and unavailable backend | Bounded versioned contracts; unavailable/unauthorized commands never become eligible candidates. |
| A03 | Run coding fixture via composed script and request verification | Expected diff and pinned checks on the final immutable snapshot; verified terminal receipt and bounded inspectable evidence. |
| A04 | Write with stale digest or escape via symlink/path race | Explicit conflict/denial; original/out-of-scope files unchanged. |
| A05 | Run child/grandchild reading secrets, escaping project, or reaching operator socket/API | Access denied by enforced runtime boundary, including when CLI task environment is modified. |
| A06 | Simultaneous same request and changed-payload replay | One effect/execution for matching identity; conflict for changed payload. |
| A07 | Start interactive process, send input, wait twice | Same owned session, monotonic output cursor; wait timeout does not kill process. |
| A08 | Cancel, expire, revoke, or abort parent with process descendants | New work stops and descendants cannot continue effects; cleanup outcome visible. |
| A09 | Catch a failed child in JS and return a success-looking value | Runtime still reports failed child and links its evidence. |
| A10 | Exceed output, memory, script CPU, or artifact limits | Explicit truncation/limit outcome; bounded server resource use and no server crash. |
| A11 | Fail after a file effect, then resubmit/inspect | Completed effect preserved and identified; no blanket script replay or false rollback. |
| A12 | Integrate isolated diff after user changes target | Conflicting target edits preserved; applied prefix and conflicts reported if partial. |
| A13 | Disconnect/reconnect during pending approval | Same durable request appears; no automatic denial or duplicate launch. |
| A14 | Agent resolves approval, stale approval arrives, or granted payload changes | Unauthorized resolution denied; stale/materially changed requests cannot execute. |
| A15 | Crash CLI/server after committed launch intent or before reply | Pre-send journal retains request ID; receipt lookup and same-ID retry recover the admission or explicit unknown outcome, never a duplicate launch. |
| A16 | Missing candidates, unrelated scope, or misleading description | No-match/fallback or correct eligible candidate; descriptions cannot grant capabilities. |
| A17 | Low-confidence/malformed JEV answer, provider outage, or lost usage | Bounded fallback and conservative accounting; no arbitrary action/zero-cost assumption. |
| A18 | Resource/grant version changes after decision | Admission rejects stale authority/state and records re-evaluation without side effect. |
| A19 | Repeat choice without progress or exhaust aggregate budget | Controller stops/returns as specified; fallback/resume does not replenish budget. |
| A20 | Resume after agent supplies a new candidate set | Same task, versioned new candidates, completed effects retained, one accounting chain. |
| A21 | Reconnect desktop and retrieve another task's artifact | Own trace replay has no duplicate events; cross-task artifact access denied. |
| A22 | PM patches Plan while user edits it | Expected-version conflict; no overwritten revision or role escalation. |
| A23 | Patch violates Stage/Gate or changes protected criteria | Server rejects or requests required approval; scheduler does not bypass constraints. |
| A24 | Draft/publish new Playbook version | Draft does not become active; publication authorized; existing pins/Plans unchanged. |
| A25 | Close desktop in background mode, then restart runtime | Work remains visible/recoverable; pending approval and unknown outcomes preserved. |
| A26 | Desktop and service start concurrently | Exactly one owner dispatches; other attaches or fails explicitly. |
| A27 | Admit task under unrelated project, or edit after a successful check | Mismatched project association is rejected; stale verification does not mark task complete. |
| A28 | Start a task from operator CLI, lose admission reply, then join with task credentials | Exactly one queued run/task; recovered admission, correct binding, and no task-token access to operator admission. |
| A29 | Reconcile interrupted execution with supported, unsupported, or abandoned evidence | Authorized append-only disposition, no relaunch, conservative cost, and no release while a process may still act. |

Each run writes an evidence directory with manifest (commit, OS, engine/backend,
models, policy/catalog versions, fixture hash, commands, seed), initial/final workspace
digests and diff, redacted request/decision/event JSONL, receipts, artifacts, process
cleanup observations, check output, and outcome summary. Include SHA-256 checksums and
one replay instruction. Record fixture JEV responses for deterministic replay; do not
claim a live model will make byte-identical choices. Pin relevant artifacts until
review/recovery is complete. Evidence must remain accessible after temp-home cleanup.

Comparison arms: C0 existing tools, C1 command/script execution with reasoning-agent
decisions, C2 C1 plus JEV. Use the same fixture starts, model/prompt snapshot, grants,
completion checks, and total budget; repeat live runs and report variation. Include
successful and failed tasks, reasoning turns/context, JEV requests/tokens, cache usage,
wall time, total measured cost, unknown cost, fallback rate, and recovery success.
Calibrate on separate tasks from the held-out comparison. Automatic rollout requires
no completion/authority/recovery regression and lower reasoning turns and intermediate
context; total cost/latency regressions block default rollout pending a documented
tradeoff. Do not declare a win using only parent-model calls or successful runs.

Implementation gates include `cargo check --workspace`,
`cargo clippy --workspace -- -D warnings`, `cargo test --workspace`, plus `swift test`
and the packaged macOS smoke flow when desktop/helper packaging changes. Format only
touched Rust crates. This specification change itself requires document/link review,
not those production build gates.

## 16. Out of scope

- Replacing all existing tools or implementing every reserved scope in M1/M2.
- Automatically giving current Plan nodes shell, browser, or coding execution.
- Arbitrary JEV-generated code, free-form shell commands, or permission decisions.
- Persistent JS heaps, transparent process survival across restart, or exactly-once
  external effects/automatic global rollback.
- Mandatory external coding-agent delegation, container-only execution, or remote
  multi-user service hosting as the initial coding interface.
- Publishing Playbook changes, granting operator authority, pushing code, or changing
  project roots solely because an agent/JEV selected an action.
- Replacing the established provider, memory, or Plan scheduler implementation as an
  incidental part of command delivery.

## 17. Spec handoff

Implement in milestone order. M0 records concrete runtime/backend decisions and
evidence; M1/M2 form the first user-visible feature. M3 and M5 have explicit domain
and lifecycle dependencies. Keep the accepted ADR as the architecture authority and
update implementation status only when the corresponding E2E artifacts exist.

Implementation is tracked in [epic #90](https://github.com/kienhaminh/rush_dino/issues/90)
and its 30 tickets (#91–#120); the [local ticket index](issues/README.md) records their
dependency order and E2E coverage. Only M0 tickets #91 and #92 are initially unblocked.
Reuse the Phase 1 tracing, Epoch, ledger and control prerequisites linked by the tickets.
An accepted ADR or a readiness label does not prove that a prerequisite is implemented;
check its integrated code and acceptance evidence before starting dependent work.
