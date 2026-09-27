# Agents compose documented commands with JEV selecting bounded next steps

Status: accepted

## Context

RushDino is operated through the native macOS app. Its server already exposes
HTTP APIs, but its lifecycle currently follows the app. Existing Plan tools and
repair commands share orchestration logic. The Plan tool currently accepts a
complete graph for creation and revision; the Plan CLI supports inspection and
selected state transitions.

ADR 0001 assigns project coordination to the project's PM. ADR 0002 defines
Plans as dynamic graphs with immutable revisions and Playbooks as versioned
Stage/Gate constraints. Their accepted direction includes patching pending nodes;
that direction is distinct from the current full-graph tool interface.

As capabilities grow, exposing every operation as a separate model tool can
increase definition size, intermediate results in context, and model round trips.
Replacing each tool call with an equivalent CLI invocation alone does not resolve
those costs. Composition, bounded results, and discovery must be part of the
interface. Whether they improve RushDino needs measurement.

Running without an open desktop app and changing how agents invoke operations
are separate changes. They can be delivered independently.

## Decision

Introduce a scoped headless interface with CLI and structured adapters backed by
the same domain operations that serve the desktop and existing tools. The primary
goal is fewer reasoning-model turns and less intermediate context while preserving
task completion quality. RushDino's own agent writes scripts to compose operations;
JEV selects bounded next steps from documented commands and task-specific
candidates supplied by that agent.

Deliver coding execution first, then Plan and Playbook authoring and coordination,
then expand to other capabilities. Independent background operation is a later
lifecycle change and is not a prerequisite for the command interface.

The desktop remains the operator surface for conversations, Plans, approvals,
traces, and administration. The CLI gains an automation interface alongside its
bootstrap, service control, and repair functions.

### Command interface

- Expose commands through a small structured execution tool and a CLI adapter.
  Structured execution passes an operation and typed arguments directly to the
  runtime; it does not construct a shell command to invoke RushDino.
- Keep validation, authorization, Plan transitions, and receipts in shared domain
  operations. HTTP, tools, and CLI adapters must not implement separate rules.
- Provide a stable capability index and on-demand `describe`/`help` output with
  schemas and examples. Discovery is scoped to the caller's permissions and must
  follow the prompt snapshot and caching policy in ADR 0005.
- Return versioned JSON with explicit status and structured errors. CLI machine
  output goes to stdout, diagnostics to stderr, with documented exit codes.
  Bound collection sizes and support pagination and field selection. Large
  outputs become scoped artifacts with a summary and retrieval handle.
- Give long-running operations a durable execution ID, status, bounded wait, and
  cancellation. Distinguish execution IDs from Plan, conversation, and provider
  session IDs.
- Support both composable low-level operations and domain commands that perform a
  complete operation, such as creating a Plan from a Playbook. A caller chooses
  the level appropriate to its task without reimplementing domain invariants.
- Keep mutations to RushDino state individually receipted. Composition defines
  ordering, approval, retry, and partial completion explicitly; a script is not
  implicitly a transaction.

### Command scopes and resource boundaries

Every command belongs to one top-level namespace, called its command scope.
Use `<scope>.<action>` as its canonical identity, `rushdino <scope> <action>` in
the CLI, and the same identity in structured calls, documentation, and traces.
Actions may contain further segments for related operations. A command has one
owning scope even when its implementation invokes operations in other scopes.

The following catalog defines the target boundaries. Example actions are proposed
interface shapes, not a claim that the current CLI implements them. Delivery
labels identify when a scope is introduced; they do not grant agent access.

| Scope | Responsibility and example actions | Resource boundary | Delivery |
| --- | --- | --- | --- |
| `catalog` | Discover scopes and command contracts: `list`, `describe` | Contracts visible to the caller; no execution authority | Coding |
| `files` | Find, read, and edit project files: `find`, `search`, `read`, `write`, `patch` | Selected workspace roots and explicitly granted paths | Coding |
| `workspace` | Inspect and isolate code changes: `status`, `diff`, `isolate`, `integrate` | Assigned project checkout, isolated workspace, and integration target | Coding |
| `exec` | Launch a program or agent-authored script: `process`, `script` | Task grants, working directory, environment, network scope, and execution limits | Coding |
| `execution` | Observe and control an existing execution: `get`, `wait`, `input`, `cancel` | Execution/process session IDs owned by or explicitly shared with the caller | Coding |
| `artifact` | Store and retrieve bounded outputs: `put`, `get`, `list` | Task/project artifacts, visibility, size limits, and retention | Coding |
| `project` | Read project context and manage project metadata or bindings: `get`, `list`, `update`, `bind-playbook` | Authorized project IDs; folder and membership changes require separate authority | Plan/Playbook |
| `plan` | Create and coordinate dynamic Plans: `create`, `get`, `list`, `patch`, `start`, `pause`, `resume`, `cancel`, `retry` | Authorized project/conversation, Plan ID, expected version, pinned constraints, and PM role | Plan/Playbook |
| `playbook` | Author and version reusable constraints: `list`, `get`, `draft`, `patch`, `diff`, `publish` | Global library visibility, draft ownership, version, and distinct publish authority | Plan/Playbook |
| `agent` | Discover specialists and delegate tasks: `list`, `describe`, `delegate` | Parent task, permitted agent roles, delegated grants, and allocated budget | Expansion |
| `conversation` | Recall and route messages: `history`, `search`, `send` | Authorized conversation IDs and separately granted send targets | Expansion |
| `memory` | Recall and update durable facts and their graph: `search`, `write`, `graph.query` | Project memory or explicitly granted shared memory and provenance | Expansion |
| `web` | Retrieve external information: `search`, `fetch` | Network grants, allowed destinations, and bounded responses | Expansion |
| `browser` | Observe and operate browser sessions: `observe`, `navigate`, `act` | Granted browser session, origins, and action permissions | Expansion |
| `media` | Produce or inspect media: `image.generate`, `image.inspect` | Granted inputs, output artifacts, provider access, and cost limits | Expansion |
| `cron` | Inspect and manage scheduled invocations: `list`, `create`, `update`, `pause` | Schedule owner, target project/Plan, and explicit scheduled-run authority | Expansion |
| `skill` | Discover execution guidance: `list`, `get` | Visible skill versions and the run's prompt snapshot | Expansion |
| `approval` | Request or inspect decisions: `request`, `get`; operator decisions: `resolve` | Caller-owned requests; resolution requires an authenticated operator | Core request path in coding; wider discovery later |
| `system` | Inspect runtime health and perform administration: `health`, `status`, `configure`, `stop` | Redacted diagnostics; configuration and lifecycle mutations require operator authority | Diagnostics as needed; administration with background lifecycle |
| `machine` | Inspect the host and its disk usage, and clear regenerable caches: `status`, `usage`, `scan`, `cleanup` | Host-wide load, memory, disk, processes and folder sizes; starting a scan and cleanup require operator authority | Expansion |

Keep launch and lifecycle operations distinct: `exec` creates an execution,
`execution` controls that execution, and `plan` controls durable orchestration.
Cancelling a process does not itself cancel or complete its parent Plan. Agent
delegation returns execution handles managed through `execution`. Project grants
cannot be widened by calling `project.update` or registering another folder.

A command namespace is a discovery category. Its permission scope is the concrete
set of resources and effects allowed by a task grant. Each command declares its
required capabilities and resource selectors; the runtime resolves them against
authenticated context and validates every requested target. Commands spanning
multiple resources require authority for all of them. Catalog visibility does
not authorize an invocation, and no namespace implies a blanket read/write grant.

Classify effects as observation, project modification, process execution,
external action, orchestration mutation, or administration. A command may declare
several effects. API adapters and subprocesses must preserve the same restrictions;
placing an administrative operation inside `exec.script` cannot expand its scope.
Scheduled and delegated execution require explicit grant lifetimes rather than
silently extending the creating task's authority.

### Command documentation

Every selectable command has a versioned contract describing:

- Its canonical identity, owning scope, contract version, and effect categories.
- Its purpose, effects, suitable situations, and situations where it does not fit.
- Typed inputs, defaults, outputs, errors, and concrete examples.
- Preconditions and the observed state needed to check them.
- Required capabilities, possible side effects, and applicable approval rules.
- Whether it is repeatable, how request identity works, and what partial failure
  means, including cancellation and recovery behavior.
- Observable completion criteria, artifact outputs, and supported follow-up
  operations.

Each scope also has an index describing its purpose, resource boundary, available
commands, and nearby scopes with different responsibilities. For example,
`files.patch` edits source files, `plan.patch` revises a task graph, and
`playbook.patch` revises an unpublished constraint draft. These distinctions are
part of the material used by JEV to route a request.

An illustrative contract fragment makes the two meanings of scope explicit:

```yaml
id: plan.patch
scope: plan
contractVersion: 1
purpose: Revise pending Plan nodes while preserving pinned Playbook constraints
effects: [orchestration_mutation]
requiredCapabilities: [plan.revise]
resources:
  project: authenticated_context.project_id
  plan: arguments.planId
preconditions:
  - plan belongs to the authorized project and conversation
  - expectedVersion matches the current Plan version
  - patch satisfies pinned Stage and Gate constraints
approval: domain_rules
```

Resource expressions above are descriptive placeholders. The runtime derives the
project context and checks the requested Plan; model-supplied IDs do not establish
ownership. Complete command contracts also include input/output schemas, examples,
errors, receipt behavior, and completion signals.

Keep this contract with the implementation and derive CLI help, structured
discovery, and JEV candidate descriptions from it. Schema changes and command
documentation ship together. Executable handlers and runtime policy remain
authoritative; a description cannot grant permission or override a precondition.

Task-specific candidates reference registered commands or a stored agent-authored
script, with arguments, expected effects, preconditions, and completion signals.
They receive task-scoped identities and immutable content references. Agent-written
descriptions are proposals, not verified claims about a script's behavior. Selecting
a candidate grants no additional capability and does not publish it to the shared
command catalog.

### Scripts and process sessions

A script is a short program authored by RushDino's agent to compose operations,
handle ordinary branches, and filter results. Provide a constrained programming
interface for structured calls and a scoped process executor for shell, Python,
Node, and project tools available on the host. Both use the task's authority.
The first delivery uses RushDino's agent directly; delegating the reasoning loop
to an external coding agent is not required.

Each script invocation starts with fresh variables. Files and artifacts hold data
needed by later invocations. Long-running or interactive processes have explicit
session handles for bounded polling, input, and cancellation. Sessions are scoped
to the task, have expiry and cleanup rules, and do not imply persistent script
variables or guaranteed survival across a runtime restart.

The model receives the script's selected output plus mandatory runtime status and
failure information. Store detailed logs as redacted artifacts within retention
and size limits; explicitly report truncation. Script output cannot hide an
underlying command failure. Registered API calls and process launches have separate
trace entries; arbitrary operations inside an external program are not represented
as individually authorized or observed API calls.

On failure, retain completed effects and return partial results with operation
identities. Do not automatically rerun the entire script or promise rollback of
external effects. Resume only after reconciling what completed. For coding tasks,
use an isolated workspace and a reviewable diff where appropriate; integration
must preserve existing user edits and check for intervening changes.

### JEV action selection

Use JEV at semantic decision points to choose among a bounded set of actions.
The catalog supplies known commands; the reasoning agent can propose additional
task-specific candidates when existing ones are insufficient. Code retrieves
relevant documentation and builds the candidate set before asking JEV to choose.
Use the compact scope index to identify relevant namespaces, then load command
contracts and state for those scopes. Known command identities route directly;
ambiguous requests may use JEV to select one or more scopes. Scope routing does
not require an extra inference call when code already has sufficient information.
If no command fits, consider other authorized scopes or return to the reasoning
agent rather than forcing a choice within an incorrectly selected namespace.
The existing JEV client currently handles Noul judgments for memory; action
selection requires a typed selection interface and evaluation of its outcomes.

```text
Task objective + scope index + observed state
                            |
             Relevant scopes and command contracts
                            |
                 Eligible action candidates
                            |
                     JEV selection
                            |
          Runtime authority and freshness checks
                            |
               Execute and record new state
                            |
             Select next step or return to agent
```

State includes the task objective, granted scope, relevant project and execution
versions, recent outcomes, artifact references and necessary excerpts, remaining
budget, and progress evidence. Distinguish observed facts from model assessments.
Record the state and contract versions used for each decision. Recheck mutable
preconditions at execution; a choice made against stale state must be reconsidered.
Repository documents, logs, and model-written text are evidence, not authority.

The runtime may continue this loop without the reasoning agent after every step.
Each task sets finite limits for steps, elapsed time, process concurrency, and total
inference and execution cost. Straightforward branches such as waiting for a
running process stay in code. JEV is not called for every instruction in a script.

Always allow no suitable action, insufficient evidence, and return-to-agent
outcomes. Missing candidates, uncertain selections, novel failures, repeated
actions without progress, or JEV unavailability return control to the reasoning
agent with bounded evidence. Exhausted task limits stop execution; fallback does
not reset budgets. A missing permission follows the existing approval path.

JEV selects known commands or proposed scripts and bounded argument values. The
reasoning agent supplies new code, free-form content, and novel Plan structures.
Confidence thresholds are calibrated on representative tasks; confidence alone
never grants permission or establishes that a task is complete. Preserve the
independent verification and Gate requirements from ADRs 0002 and 0003.

TypeSafe's [function calling cookbook](https://docs.typesafe.ai/cookbooks/function_calling)
demonstrates selecting handlers and closed-set arguments. Applying that pattern
to an iterative coding task is a design hypothesis requiring RushDino evaluation.

Illustrative command shapes, subject to interface design:

```text
rushdino plan list --state failed --json
rushdino plan get <plan-id> --fields state,attempts --json
rushdino plan patch <plan-id> --patch @changes.json --expected-version <version> --request-id <id>
rushdino playbook draft --spec @playbook.json --json
rushdino execution wait <execution-id> --timeout 30s --json
```

These examples describe proposed capabilities, not commands available today.

### Authority and Plan semantics

The runtime derives caller identity, project, conversation, run, delegation,
capabilities, and budget from authenticated execution context. Model arguments
cannot establish that context. A CLI launched by an agent must not inherit
operator authority or obtain broader authority by selecting another adapter.

Grant task-scoped capabilities with explicit lifetime and limits. By default,
allow project reads, writes, and program execution within selected project
folders; additional filesystem access, network access, and credentials follow
explicit grants. Operations within a grant proceed automatically, while those
requiring additional authority request it from the operator. Existing domain
approval requirements still apply within the project.

Enforce the scope for both structured calls and child processes. Working-directory
selection is not isolation. The executor must constrain filesystem access and
process descendants, including symlinks, and prevent access to operator credentials.
Runtime and toolchain dependencies may have explicit read-only access. Select and
verify the platform enforcement mechanism before enabling arbitrary scripts.

Main routes requests and allocates project budgets. A project PM may coordinate
its Plans within its assigned authority. Specialists receive only the operations
needed for their tasks; the command interface does not automatically grant Plan
control to delegated agents. Enabling the PM model requires an explicit runtime
role policy, since the current Plan tool rejects delegated callers.

Plan changes follow ADR 0002: patches to pending nodes compile into a new
immutable revision, checked against the pinned Playbook and `expectedVersion`.
Changes to objectives or criteria, or removal of started nodes, require operator
approval. Publishing Playbook changes remains a distinct operator decision.

The interface supports drafting and revising Playbooks as well as creating and
controlling Plans. Playbook changes produce a diff and require Publish to become
effective; running and pinned Plans retain their selected version. Creating a
draft through a command does not publish it.

The scheduler owns node dispatch, Gate checks, attempt intent, and budget
reservations. An action command cannot bypass these through a direct execution
path. Adding shell, browser, or coding execution to Plan nodes is a separate
capability change; current nodes support provider-based content work.

Mutations to RushDino state carry stable request identities. Retrying the same
identity and payload replays its receipt; reusing an identity with a different
payload is rejected.
Version conflicts are returned for re-planning rather than silently overwritten.
An uncertain external outcome remains uncertain until reconciled; a receipt does
not guarantee exactly-once external effects.

### Approvals and traceability

Every command passes the applicable policy and approval checks. Agents cannot
approve their own requests. Each registered command and process execution produces
an attributable child span under the calling run, consistent with ADR 0003,
including outcome, latency, usage when known, and redacted, bounded input/output or
artifact links. JEV decision spans record candidate identities, state and contract
versions, selection, available probabilities, and the runtime's resulting action.

Approvals are durable runtime state. If no operator surface is connected, an
operation requiring approval waits within its configured deadline and budget.
Timeout or rejection ends the wait with an explicit outcome. Approval resumes
the same operation only after its scope and relevant state are revalidated.

### Background runtime

Background mode is explicitly enabled. A single service owner manages server
startup, shutdown, and restart; the desktop connects to that instance. Closing
the app detaches the client while service stop remains an explicit action.
Desktop-managed operation remains available during migration.

Retain exclusive dispatcher ownership for each runtime home and database. Define
startup attachment and ownership transfer so desktop and service processes cannot
both dispatch Plans. Commands connect to the owning runtime rather than starting
an execution engine of their own.

Persist attempt intent, receipts, pending approvals, and recoverable execution
state before side effects. After restart, reconcile interrupted attempts and
budget holds; do not automatically repeat uncertain external actions. Durable
operation state does not imply that every external process can be resumed.

## Considered options

- **Add a dedicated tool for every operation:** simple schemas, but grows the
  model-facing surface and does not provide composition or shared discovery.
  Retain dedicated tools where their interaction benefits justify them.
- **Use unrestricted shell as the RushDino control interface:** offers composition,
  but makes authority, validation, and structured outcomes dependent on shell
  parsing and process credentials. Keep shell execution as a separately scoped
  capability for coding and system tasks.
- **Wrap every API endpoint in a CLI command:** useful for automation, but does not
  itself reduce model turns or intermediate context. Commands should represent
  domain operations and support bounded composition.
- **Ask the reasoning agent after every command:** flexible, but retains the
  round trips targeted by this decision. Use JEV for bounded semantic choices
  and return to the reasoning agent when new reasoning or content is needed.
- **Let JEV generate arbitrary commands or authorize execution:** typed action
  selection operates over supplied candidates. Runtime grants and deterministic
  checks enforce execution authority independently of model judgments.
- **Keep script variables alive across the entire task:** adds hidden state to
  retries and replay. Use explicit artifacts and process sessions instead.
- **Ship a daemon and replace all tools at once:** couples lifecycle migration to
  interface changes and prevents evaluating their effects independently.

## Delivery and verification

1. Deliver a coding loop: locate code, edit, run build/tests, inspect failures, and
   revise. Start with `catalog`, `files`, `workspace`, `exec`, `execution`, and
   `artifact`, plus the core approval request path and necessary diagnostics.
   Provide documented commands, both adapters, task scope enforcement,
   fresh script invocations, process sessions, and bounded output with artifacts.
2. Add JEV selection over catalog and agent-proposed candidates with explicit state,
   progress tracking, limits, and fallback. Compare existing tools, script
   composition alone, and script composition with JEV on the same coding tasks.
3. Add `project`, `plan`, and `playbook` authoring and control as the PM role policy
   and Plan patch semantics become available. Preserve versions, Gates, receipts,
   and approvals.
4. Expand the command catalog to remaining capabilities based on demonstrated
   benefit. Deliver background lifecycle ownership, durable approval waits, and
   restart reconciliation separately before enabling unattended operation.

Evaluate task completion, reasoning-model turns, JEV calls, input/output tokens,
cache usage, total inference cost, latency, and recovery under the same task and
reasoning-model conditions. Include retrieval and JEV overhead, incorrect choices,
fallback frequency, and failure to make progress. Fewer exposed tools or fewer
reasoning-model turns alone are not acceptance criteria.

E2E verification must cover equivalent scoped outcomes across adapters, denied
cross-project access and privilege escalation, receipt replay and version
conflicts, partial script failure, process cancellation and cleanup, scope
enforcement on child processes, and preservation of mandatory error output.
Verify canonical command identity and contract consistency across adapters,
scope routing and no-match handling, resource checks on every target, and prevention
of privilege escalation through project bindings, scripts, or delegated execution.
Exercise missing or misleading candidate documentation, stale state, uncertain
JEV choices, JEV failure, no-progress loops, and exhausted budgets. Verify draft
Playbooks stay unpublished and Plan mutations preserve pinned constraints.
Background verification must cover approval without an open UI, restart after
committed intent, and one dispatcher when app and service startup overlap.
Save redacted decision state, command-contract versions, scripts, traces, receipts,
workspace diffs, test/build output, and artifacts with the commands and isolated
runtime setup needed to repeat each scenario. Recorded JEV responses support
deterministic replay; live selection is evaluated separately over repeated runs.

The implementation design must choose the script runtime and process isolation
mechanism and calibrate selection thresholds and task limits before rollout.
These choices must satisfy this contract and the coding evaluation; this ADR does
not fix a particular interpreter or assume performance thresholds without data.

## Consequences

The interface can grow without requiring all capability schemas or intermediate
data in every model request. Performance benefits remain a hypothesis until the
comparison demonstrates them.

CLI automation becomes a supported consumer of the runtime contract. Schema
compatibility, command documentation, discovery, capability scopes, durable waits,
and service lifecycle become explicit maintenance responsibilities. Desktop
visibility must continue through command and process traces even when one model
call composes several operations.

JEV adds inference cost and service availability to action selection. Bounded
fallback preserves the reasoning agent's ability to handle novel situations,
while measured task outcomes determine where JEV remains useful.
