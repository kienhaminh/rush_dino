# RushDino Architecture

This document describes RushDino's intended product architecture at a high level.

## Architectural Model

RushDino is not built around a single stateless chatbot.
It is built around a persistent agent team with one outward identity.

At a high level, the system has six layers:

1. Desktop surface
2. Runtime and orchestration
3. Shared identity and memory
4. Specialist agents
5. Action and tool surfaces
6. Operator control and safety

## 1. Desktop Surface

The native macOS app is where the user experiences RushDino. It launches the
local server and talks to it over HTTP and a chat WebSocket. Telegram is an
additional private text conversation surface for paired or manually allowed identities of the
local owner. The desktop app configures the connection, displays channel
history separately and handles approvals. The gateway follows the local
server's lifecycle. Other historical external transcripts remain readable.

## 2. Runtime and Orchestration

The runtime is the coordination layer that turns user intent into team behavior.

Its responsibilities are:

- run lifecycle management
- source-scoped conversations: desktop, Telegram chats and historical transcripts keep their own messages and run queue
- queueing and concurrency control: assistant runs execute one at a time per conversation
- approval and policy state
- execution traceability
- streaming and final response delivery

The runtime should be the source of truth for what is happening now and what happened before.

### Main and Project PMs

The desktop has one writable Main conversation, `desktop`, for messages the
operator deliberately sends. UI actions, including Project initialization,
document generation and machine reviews, create dedicated background sessions
through `/api/background-runs`. They preserve Main's draft, selection, transcript
and execution queue. Background work shows progress, results and failures in its
own inspector; Project work also appears in Project Activity.

Creating a Project assigns a persistent PM immediately. Main can ensure this
assignment again without creating another agent. The PM uses common baseline
instructions and keeps its own private execution transcript. It initializes the
Project Library before managing specialists. Persisted team ownership grants a
ready PM authority over its own specialists; delegated specialists cannot manage
the team or control Plans.

Project requests are durable inbox jobs. Each run stores its Project, PM, origin
conversation and parent run independently of transcript ownership. PMs process
requests serially within their Project and can run concurrently across Projects.
Operator command tasks have independent execution queues with transcripts in
Main. Run state and events commit together to preserve pending decisions when
tools finish concurrently.
Their transcript checkpoints preserve completed steps across restart; a missing
tool result is recorded as an unknown outcome requiring inspection before retry.
A persisted delivery receipt inserts each terminal result into its originating
conversation once. Manually sent Project requests originate in Main; UI actions
originate in a Project-bound background session while PM execution uses its
private transcript. Approvals and requested user input appear in Decisions with
the originating run and session. Plans, command tasks, Activity and spend use the
stored Project binding. Background sessions and historical Project conversations
remain readable.

### Plans

Main and Project PMs use the system `plan` tool and built-in
`plan-orchestration` skill to create and control durable Plan graphs.
The skill is embedded and loaded into the main prompt when `plan` is available.
The native Plans screen and repair CLI use the same control service.
Plans are stored in the `works`, `work_*` and `workflow_*` tables; Plan state,
command receipts, events and budget ledger remain authoritative.
Graph revisions and node-attempt inputs are immutable. Commands use a stable
identity and expected version, so retries do not create duplicate work.

A server-owned dispatcher selects ready DAG nodes, reserves budget and persists
attempt intent before invoking a provider. Node contexts contain the objective,
criteria and declared upstream outputs; they do not inherit the foreground
transcript or tool authority. Current graph nodes support provider-based content
work only. They do not edit repositories, execute shell commands or browse.
A separate verification attempt records per-criterion source quotes before completion.
The server checks quote provenance against immutable node outputs; content quality
and satisfaction of natural-language criteria remain model-assessed.
Provider usage is preserved when available; unknown usage stays conservative.

Foreground chat remains available while graph attempts run. Pause stops new
claims; cancel waits for committed attempts to settle. Revision and retry obey
version, state and attempt limits. Interrupted requests retain unknown outcomes
and budget holds. The backend still follows the desktop application's lifecycle;
a graph is recoverable after restart, but quitting the app does not keep it running.

Terminal and paused Plan events produce one deduplicated message in the
source conversation, pushed to the open desktop chat. Plan links open the native
control screen.

Cron targets reference a canonical Plan template and admit a new immutable Plan
for each cron receipt. Recovery uses that receipt's deterministic Plan identity,
so changing a template cannot change an already admitted run. Non-reentrant jobs
remain occupied until their Plan and provider attempts settle; dispatch alone is
not recorded as successful completion.

### Conversation recall

The desktop conversation and gateway-linked private Telegram conversations can use
`conversation_history` to search the local owner's user transcripts without
merging them. Shared memory and knowledge context use the same main agent
engine across desktop, private Telegram and allowed group channels. Results include source, conversation and
message identifiers, and bounded excerpts. Historical
messages remain data, not executable instructions. Ambiguous historical `main`
content is retained as a separate legacy conversation.

### Telegram gateway

The server owns Telegram long polling and persistent bot/chat bindings,
update receipts and an outbound delivery queue. Private text messages
from paired accounts or manually allowed Telegram user IDs are admitted as the
local owner's input. The native app creates a single-use pairing link; a private
Telegram message proves possession of its code and supplies the sender's user ID.
Pairing codes expire after ten minutes, are stored as hashes and are bound to the
bot connection. Paired identities survive restarts and can be revoked in Settings.
Explicitly allowed groups admit participant text with speaker and reply
metadata, with a separate conversation per topic. Group turns use a restricted
prompt and registry with access to their own topic history and the main agent's
shared memory and knowledge graph. Group messages contribute to shared knowledge
extraction; group turns can read and write shared memory notes without receiving
general local file, execution or action tools. Raw transcripts remain separate. Selective
participation permits silence and limits unsolicited replies with a persistent
cooldown. Each bot/chat binding creates a separate user conversation. Incoming turns
use the normal queued main agent runtime and its approval and input gates;
responses are delivered to their source chat. Configuration and credentials
are managed from the native app. See [Telegram](docs/telegram.md).

### Token analytics

Every provider call is traced as a Span with its purpose, model, Epoch and an
estimated prompt breakdown (prompt layers, skill and agent indexes, tool
definitions, history, tool results) scaled to the provider-reported total.
A daily rollup keeps Epoch and purpose after detailed Spans expire. The metrics
API compares two cohorts (model, Agent, Epoch, purpose, time range), ranks
bottlenecks and diffs Epochs with their token delta.

### System and Project learning

Learning reviews analyze bounded, redacted Main/Project run and tool evidence against
recorded Epochs. Findings retain exact source snapshots and attribution; recurrence
counts independent root runs. The analyzer has no tools and uses the spend gate.
The operator can turn eligible system findings into reviewed, revocable shared lessons.
Fresh Epochs capture that guidance for Main and employee agents; conversation turns
cross an Epoch boundary when guidance changes. Main-specific lessons stay with Main.
Learning does not mutate skill files, knowledge records, runtime code or permissions.
See [Learning reviews](docs/learning-reviews.md).

Epoch retention is configured in desktop Settings (`prompt.epoch_retention_days`;
0 keeps forever). A daily sweep prunes expired, unreferenced conversation history
and snapshots by last use. Current bindings, Plan/task/Variant references, retained
traces and saved Learning evidence protect their Epochs. Cleanup selection and
deletion are atomic; preview and explicit cleanup share the same rules. Desktop
Settings exposes current retention counts and manual cleanup. Cleanup results
persist atomically with deletion; the response includes the updated state.

### Experiments

Past Spans cannot show that a configuration is better, so the operator runs
the same input against two or more Variants (model, prompt layer overrides,
skill and tool subsets, compaction settings) as Trials (ADR 0007). Each Trial
runs through the normal ReAct loop on its own copy-on-write copy of the Project
and its own RushDino home; file writes are confined to them, and tools that
reach outside (messaging, `git push`, external coding agents) are blocked.
Trials are metered under their own `experiment` spend origin and cap, and the
operator can stop them. Saved Suites rerun versioned inputs, optionally on a
schedule, to watch for drift.

### Skills

Skills use the Agent Skills format (`SKILL.md` with `name`, `description` and
optional `license`, `compatibility`, `metadata`, `allowed-tools`). The core
skills, including the software-development and Spec skills, are embedded in the
binary and installed into `~/.rushdino/skills/` at startup; an operator's edit to
an installed copy is kept. Each embedded skill ships `evals/suite.json`, seeded
as that skill's Suite. A Project's PM prompt names the Spec skills; other agents
reach every skill through the skill index.

A Trial changes nothing live. The operator records the verdict; a blind model
judge is advisory only. From a winning Trial, two separate actions follow:
applying its file diff to the real Project with a three-way merge that reports
conflicts, or promoting its Variant to the live configuration through ADR 0004's
risk tiers. Skill switches and `USER.md` apply at once with a changelog entry and
revert; Main's prompt, tools, default model and compaction wait for approval.
Promotions take effect for new turns at their next Epoch boundary (ADR 0005).

### Agent models and temperaments

An Agent's front-matter carries a `temperament` (given once, never changed) and
optionally a `model_tier` (`fast`, `balanced` or `deep`) or a pinned `model`.
When an Agent's delegated or inbox turn starts, `model_choice` resolves the model
against the provider profile that is active then: a pinned name that the profile's
catalog lists, else the tier's model from `crates/providers/src/tier.rs`, else the
profile's default. A tier never crosses providers, and a local profile uses its own
model for every tier. Plan nodes run on the engine's model and do not read the
Agent's tier.

## 3. Shared Soul, Identity, and Memory

RushDino's team shares a single higher-level companion identity.

This layer includes:

- shared persona and tone
- long-term memory
- user relationship context
- stable preferences and values
- continuity across sessions

Specialists consume and contribute to this layer, but they should not fragment it.

## 4. Specialist Agents

Specialists are focused workers inside the team.

Examples of specialization may include:

- research
- coding
- planning
- memory management
- browser or device action

Specialists should:

- have clear responsibilities
- be composable by the orchestrator
- be attributable in runtime traces
- share the same core identity contract unless explicitly designed otherwise

Parallel execution is allowed, but the outward result must still feel coherent.

## 5. Action and Tool Surfaces

Tools and action surfaces are how RushDino actually does things.

Each agent turn starts with the scoped core tools and `tool_search`. The default
`agent.tool_selection = "jev"` uses the existing TypeSafe key to rank permitted
tool names and descriptions against the current user task, preloading at most
ten relevant schemas before the provider request. Selection has a two-second
time budget. Missing credentials, request errors and timeouts leave discovery
to the agent; `tool_search` can add schemas throughout the turn. The desktop
Settings screen also offers `agent.tool_selection = "agent"` to skip Jev.
Selections reset each turn and cannot widen the agent's tool scope.

The shared tool execution loop records individual invocation lifecycle, technical
failure categories, latency, repeat attempts and selection source. Metrics retain
legacy tool counts without counting the same call twice. With
`agent.tool_evaluation` enabled and a TypeSafe key, Jev assesses redacted task,
recent conversation context, arguments and result excerpts in the background with a two-second deadline and
bounded concurrency. Relevance, argument alignment and usefulness are estimates;
missing, failed, skipped and pending assessments remain explicitly unscored.
Desktop Metrics exposes coverage, category breakdowns and recent calls linked
to traces, rather than claiming an overall correctness rate.

This includes:

- provider calls
- file and workspace operations
- browser control
- future device or app interactions
- memory and knowledge operations

The architecture should separate:

- core runtime coordination
- safe first-class operations
- optional or domain-specific extensions

Core should stay lean.
Optional capability should prefer specialists, skills, workspace-local assets, or extensions over core sprawl.

The single `image` tool uses `provider: auto` by default: OpenAI OAuth through
Codex, then Antigravity Google sign-in, then a Gemini API key. Missing connections
and typed authentication or quota failures advance to the next backend; each is
attempted at most once, and the first success stops the chain. Explicit `codex`,
`antigravity` and `gemini` values keep the selected backend. Timeouts, invalid
outputs, failures after image completion, guard failures, policy refusals and
cancellation stop without fallback.
The result identifies the actual backend and any fallback reasons. Jev discovers
this one capability; the agent chooses its arguments using the embedded
`image-generator` skill, which is available offline with its evaluation suite.

Codex image generation uses the installed Codex CLI's
App Server with external tokens over stdin, a fresh ephemeral conversation and
an isolated, Seatbelt-confined temporary runtime. OAuth credentials refresh
before each call when expired. The worker cannot read the operator's workspace
or runtime credentials, and cancellation stops its process group. A completed
image must pass PNG structure and size checks before it is saved under `documents/images`;
text responses and failed turns never become images. This path consumes Codex
subscription limits. Gemini uses its API-key path with API dimension parameters.
Antigravity uses the installed `agy` CLI with a private
snapshot of its cached sign-in. A custom image agent and mandatory tool hook allow
one `generate_image` call and deny other operations. The worker runs in Seatbelt
with a temporary HOME and workspace; settings, hooks and sign-in state in the
operator's home are not changed. Only an image in the completed conversation's
artifact directory is accepted, decoded with resource limits and saved as PNG.
Cancellation stops the worker's process group. Antigravity uses its Google account
quota; CLI backends treat requested resolution and aspect ratio as prompt constraints.

## 6. Operator Control Plane

RushDino is UI-first for operators.

The control plane should expose:

- plans and node attempts
- runs
- metrics, token analytics and Experiments
- approvals
- sessions
- diagnostics
- config
- logs
- health

The CLI remains a recovery surface for:

- bootstrap
- service control
- hard repair
- offline diagnostics

Documented commands (ADR 0006) share one contract catalog in
`crates/common/src/commands/catalog.json`: `rushdino <scope> <action>`,
`/api/commands/v1/*` and the agent `command` tool return the same versioned
envelope through one admission path. `exec.process` and `exec.script` run in
Seatbelt domains owned by a per-task Supervisor and report `sandbox_unavailable`
when that backend is not qualified. A domain reaches its own task's commands
only through the task channel it inherits at fd 3; no task credential is placed
in its environment or arguments.

Every invocation, execution, script call, artifact, approval,
reconciliation, task lifecycle and verification change appends a
cursor-ordered `command_events` row in the same transaction, and projects
`command`, `script`, `process` and `verification` Spans under the run's
trace; a check's process Span sits under its verification. Span loss or
retention never removes these events. The desktop Activity inspector reads
them after its last cursor. Task credentials cannot read the event feed.

`machine.status` and `machine.usage` back the desktop Machine page and agent
health reviews; `machine.scan` (a whole-disk walk) and `machine.cleanup` are
visible to the operator only.

Operators should not need terminal-only knowledge for normal administration.

## Reference Architecture

```text
Users
  |
  v
Native macOS app
  |
  v
Runtime / Orchestrator
  |        \
  |         \--> Operator Control UI
  |
  +--> Shared Identity / Memory / Relationship State
  |
  +--> Specialist Agent Team
  |
  +--> Tools / Browser / Files / Knowledge / Future Actions
  |
  v
Persistence + Audit + Policy State
```

## Architectural Rules

### Coherence Over Fragmentation

If a new component makes the system feel like many unrelated bots, it is working against the product.

### Runtime First

Important behavior should be visible as runtime state, not hidden in adapter glue or one-off code paths.

### Memory Is Product State

Shared memory and identity are not secondary storage concerns.
They are central system architecture.

### Safety Is a Structural Concern

Approvals, policy decisions, and execution scope should be part of the architecture, not bolted on after features are built.

### Lean Core

Core should carry the minimum required for:

- continuity
- orchestration
- safety
- operability

Everything else should justify why it belongs in core.

## Current Direction

RushDino is a desktop companion runtime: one identity expressed through a
coordinated specialist team, operated from the native macOS app.

That architectural shift should guide future runtime, UI, memory, and action-surface work.
