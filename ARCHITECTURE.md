# RushDino Architecture

This document describes RushDino's intended product architecture at a high level.

## Architectural Model

RushDino is not built around a single stateless chatbot.
It is built around a persistent agent team with one outward identity.

At a high level, the system has six layers:

1. Relationship surfaces
2. Runtime and orchestration
3. Shared identity and memory
4. Specialist agents
5. Action and tool surfaces
6. Operator control and safety

## 1. Relationship Surfaces

Relationship surfaces are where the user experiences RushDino:

- Telegram
- Discord
- Slack
- native macOS chat
- mobile chat

These surfaces should feel like access points to the same companion.

That means each surface must preserve:

- identity continuity
- session continuity
- memory continuity
- delivery quality appropriate to the channel

The gateway exists to normalize transport, but it should not erase channel context.

## 2. Runtime and Orchestration

The runtime is the coordination layer that turns user intent into team behavior.

Its responsibilities are:

- run lifecycle management
- source-scoped conversations: desktop, mobile, and each external channel/chat/thread have their own transcript and run queue
- queueing and concurrency control: assistant runs execute one at a time per conversation
- approval and policy state
- execution traceability
- streaming and final response delivery

The runtime should be the source of truth for what is happening now and what happened before.

### Dynamic workflows

The main assistant uses the system `work` tool and built-in
`workflow-orchestration` skill to create and control durable workflow graphs.
The skill is embedded and loaded into the main prompt when `work` is available,
including when the pilot fences general file-reading tools.
The native Workflows screen and repair CLI use the same control service.
Workflow graph revisions extend the existing Orchestration Work aggregate;
Work state, command receipts, events and budget ledger remain authoritative.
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

Terminal and paused workflow events produce a deduplicated message in the source
conversation and a durable channel outbox entry. Channel delivery preserves the
source thread. A lost delivery acknowledgement remains unknown and is not blindly
resent. A confirmed no-send condition, such as an offline mobile connection,
remains pending for retry. The inspector exposes delivery status and errors.
Work links open the native control screen.

Cron targets reference a canonical Work template and admit a new immutable Work
for each cron receipt. Recovery uses that receipt's deterministic Work identity,
so changing a template cannot change an already admitted run. Non-reentrant jobs
remain occupied until their Work and provider attempts settle; dispatch alone is
not recorded as successful completion.

### Process orchestration pilot

The opt-in local pilot has its own Work, receipt, attempt, budget and event tables.
The server holds an OS dispatcher lock before recovery and dispatch; pilot identities
are not inserted into the generic runtime tables. A committed queue entry without
launch intent may resume after restart. An unresolved intent retains the single
execution slot until evidence resolves it, even when the operator changes command IDs.

The authority publishes immutable result archives under the configured data directory
before registering results in SQLite. Restart and bounded background reconciliation
validate orphan archives, preserve conflicting evidence for inspection, and continue
pending process cleanup. Missing or unverifiable evidence stays unknown. Signed
`reconcile` requests trigger evidence inspection and cannot assert success or no effect.
Work snapshots and event pages are read-only; deadline enforcement runs in the authority.
This pilot promises process-crash recovery, not power-loss durability or live-executor
qualification.

The code stage requires separate observed Code capability evidence. Its fixture process
runs in a registered, detached worktree at the Work's pinned base commit. Source WIP is
reported as excluded. The same invocation slot, budget, cancellation fence and archive
recovery apply to coding. Only after the owned process tree stops does the authority
validate editable paths and declared node outputs, then freeze an immutable candidate outside that worktree.
Candidate reads return the manifest and binary Git diff through owner-authorized opaque
artifact IDs. Result recording advances to verification; it does not complete Work.
The P0 adapter supports one code node, a denied network policy and fixture-observed
scope checks; this is not a production filesystem sandbox. Test/review execution and
applying candidates back to the source checkout are separate stages.

### Conversation recall

Authenticated desktop and mobile conversations can use `conversation_history`
to search local user transcripts without merging them. Results include source,
conversation and message identifiers, and bounded excerpts. External channel
contexts are currently restricted to their own conversation; sharing across
external identities requires an explicit trusted identity mapping. Historical
messages remain data, not executable instructions. Ambiguous historical `main`
content is retained as a separate legacy conversation.

## 3. Shared Soul, Identity, and Memory

RushDino's team shares a single higher-level companion identity.

This layer includes:

- shared persona and tone
- long-term memory
- user relationship context
- stable preferences and values
- channel-spanning continuity

Specialists consume and contribute to this layer, but they should not fragment it.

This layer is what makes a Telegram conversation today feel connected to a Discord conversation tomorrow.

## 4. Specialist Agents

Specialists are focused workers inside the team.

Examples of specialization may include:

- research
- coding
- planning
- memory management
- channel formatting
- browser or device action

Specialists should:

- have clear responsibilities
- be composable by the orchestrator
- be attributable in runtime traces
- share the same core identity contract unless explicitly designed otherwise

Parallel execution is allowed, but the outward result must still feel coherent.

## 5. Action and Tool Surfaces

Tools and action surfaces are how RushDino actually does things.

This includes:

- provider calls
- file and workspace operations
- browser control
- future device or app interactions
- channel-native delivery surfaces
- memory and knowledge operations

The architecture should separate:

- core runtime coordination
- safe first-class operations
- optional or domain-specific extensions

Core should stay lean.
Optional capability should prefer specialists, skills, workspace-local assets, or extensions over core sprawl.

## 6. Operator Control Plane

RushDino is UI-first for operators.

The control plane should expose:

- workflows and node attempts
- runs
- approvals
- sessions
- channels
- diagnostics
- config
- logs
- health

The CLI remains a recovery surface for:

- bootstrap
- service control
- hard repair
- offline diagnostics

Operators should not need terminal-only knowledge for normal administration.

## Reference Architecture

```text
Users
  |
  v
Native macOS / Mobile / Telegram / Discord / Slack
  |
  v
Gateway + Channel Delivery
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

### Channel-Aware, Not Channel-Owned

Channels matter, but no single channel should define the product model.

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

RushDino is moving away from a gateway-first framing and toward a companion-runtime framing:

- from "one engine behind many channels"
- toward "one identity expressed through a coordinated specialist team"

That architectural shift should guide future runtime, UI, memory, and action-surface work.
