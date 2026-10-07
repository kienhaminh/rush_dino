# RushDino Architecture

This document describes RushDino's architecture at a high level. The code is the
reference; what is not built is marked `(planned; ADR n)`, as in `CONTEXT.md`.

## Architectural Model

RushDino is not built around a single stateless chatbot.
It is built around a persistent agent team with one outward identity.

At a high level, the system has six layers:

1. Desktop surface
2. Runtime and orchestration
3. Shared soul, identity and memory
4. Specialist agents
5. Action and tool surfaces
6. Operator control plane and safety

## 1. Desktop Surface

The native macOS app is where the user experiences RushDino. It launches the
local server and talks to it over HTTP and a chat WebSocket. A floating chat
reaches Main from any page, and the Dino settings panel shows Main's model,
identity files, skills and spend. The agent's questions are cards in the chat. Telegram is an additional text conversation surface for paired or
manually allowed identities of the local owner, in a private chat and in allowed
groups. The desktop app configures the connection, displays channel history
separately and relays the agent's questions. The gateway follows the local server's
lifecycle. Other historical external transcripts remain readable.

## 2. Runtime and Orchestration

The runtime is the coordination layer that turns user intent into team behavior.

Its responsibilities are:

- run lifecycle management
- source-scoped conversations: desktop (Main), background sessions, Telegram chats and historical transcripts keep their own messages and run queue
- queueing and concurrency control: assistant runs execute one at a time per conversation
- policy state
- execution traceability
- streaming and final response delivery

The runtime should be the source of truth for what is happening now and what happened before.

### Main and Project PMs

The desktop has one writable Main conversation, `desktop`, for messages the
operator deliberately sends. UI actions, including Project initialization,
Spec generation and machine reviews, create dedicated background sessions through
`/api/background-runs` (ADR 0013, amending ADR 0010). They preserve Main's draft,
selection, transcript and execution queue. The Background work sheet lists each
session's state, result or failure, and Project work also appears in Project
Activity. A background session takes no follow-up message. A Project's session
runs through its PM; a general session, such as a machine review, runs the
Operator prompt with the short tool list of its `kind`. Learning reviews count
completed and failed background sessions as evidence.

Creating a Project assigns a persistent PM immediately and leaves Main's
transcript and draft intact. Main discovers Projects and their PMs through the
`project` tool's search or list actions, then dispatches questions or work to the
assigned PM. A conversation's prompt for Main leaves out the PMs and specialists
of Projects, so creating one is not a pending change; a Plan run's Epoch lists
them, since its nodes may use them. Main can ensure the PM assignment again
without creating another agent. The PM uses common baseline instructions and
keeps its own private execution transcript. Its first request initializes the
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
private transcript. Requested user input appears as cards in the chat,
labelled with their conversation; a background session runs its tools without
asking, and a question it raises waits as awaiting input. Plans, command tasks, Activity and spend use the
stored Project binding. Background sessions and historical Project conversations
remain readable.

### Project Library and Specs

Each Project has a Library: a RushDino-managed folder its agents write to, plus
linked Project folders they only read. A per-Project SQLite FTS5 index (BM25,
re-ranked by Jev, refreshed when a search runs) covers the text files of both
(ADR 0009). A task sees its own Project's Library and Knowledge plus global
Knowledge, never another Project's. Uploads (PDF, Word and similar) come from the
desktop app only.

A Spec describes one feature or area of a Project and changes only through
revisions (ADR 0008): a draft is edited in place, the operator's approval makes it
an immutable revision, and a later change is a new revision that needs approval
again. The Markdown lives in the managed folder; status, revision number, approver
and content hash live in the database, which refuses writes to an approved file. A
Plan declares the revisions it implements and is admitted only if every acceptance
criterion is covered by a node or marked out of scope. The criteria and changed
sections of approved revisions are pinned into the Project's Epoch.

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
and budget holds. A server the app launches follows the app's lifecycle, so
quitting the app stops it; a graph is recoverable after restart. `rushdino start`
runs the server as a launchd or systemd service that outlives the app.

Terminal and paused Plan events produce one deduplicated message in the
source conversation, pushed to the open desktop chat. Plan links open the native
control screen.

Cron targets reference a canonical Plan template and admit a new immutable Plan
for each cron receipt. Recovery uses that receipt's deterministic Plan identity,
so changing a template cannot change an already admitted run. Non-reentrant jobs
remain occupied until their Plan and provider attempts settle; dispatch alone is
not recorded as successful completion.

### History storage

SQLite keeps authoritative message text once and a derived external-content FTS
index. Canonical presentation text is reconstructed from that same `content`
instead of storing duplicate fallback/block strings. Rich layouts retain their
block data; independent fallbacks and unknown legacy payload shapes keep full
JSON. The persistence mapper restores the existing Message API representation.
Forward migrations normalize eligible old payloads and merge FTS segments; no-op
text updates do not rewrite the index. This storage format is independent of
context compaction and transcript retention.

### Conversation recall

Main and gateway-linked private Telegram conversations can search the owner's
transcripts and internal agent sessions through `conversation_history` without
merging them. Stored message content has a derived FTS5 index, backfilled on
upgrade and maintained transactionally on inserts, updates and deletes. Search
uses quoted OR terms, BM25 relevance and date/id tie-breakers, returning bounded
match-centered excerpts with source, kind, Project and conversation/message ids.
Search pagination carries the relevance rank; chronological `read` retains its
date/id cursor and larger excerpts. `get` reads a message by id in Unicode character
chunks; `nextOffset` reaches the entire stored text without an unbounded tool
response. Cursors belong to the same query and filters; they do not freeze the
corpus against concurrent writes. Trusted Main on desktop or owner-linked private
Telegram can recall across every local Project, including agent sessions and
Background transcripts. Other Project-bound callers stay within their Project;
external/group callers remain restricted to their own conversation. Delegated
agents do not gain this tool. Explicit reset/delete still removes history;
previously deleted originals cannot be recovered from summaries. Historical
messages are data. Desktop, private Telegram and allowed groups share the main
engine's memory/Knowledge context. Pre-baseline databases are backed up and rebuilt
without carrying history; unknown newer migration versions are refused
([schema behavior](docs/schema.md)).

### Telegram gateway

The server owns Telegram long polling and persistent bot/chat bindings,
update receipts and an outbound delivery queue. Private text messages
from paired accounts or manually allowed Telegram user IDs are admitted as the
local owner's input. The native app creates a single-use pairing link; a private
Telegram message proves possession of its code and supplies the sender's user ID.
Pairing codes expire after ten minutes, are stored as hashes and are bound to the
bot connection. Paired identities survive restarts and can be unpaired from
Channels > Telegram.
Explicitly allowed groups admit participant text with speaker and reply
metadata, with a separate conversation per topic. Group turns use a restricted
prompt and registry with access to their own topic history and the main agent's
shared memory and knowledge graph. Group messages contribute to shared knowledge
extraction; group turns can read and write shared memory notes without receiving
general local file, execution or action tools. Raw transcripts remain separate. Selective
participation permits silence and limits unsolicited replies with a persistent
cooldown. Each bot/chat binding creates a separate user conversation. Incoming turns
use the normal queued main agent runtime and its input gate;
responses are delivered to their source chat. Configuration and credentials
are managed from the native app. See [Telegram](docs/telegram.md).

### Token analytics

Every provider call is traced as a Span with its purpose, model, Epoch and an
estimated prompt breakdown (prompt layers, skill and agent indexes, tool
definitions, history, tool results) scaled to the provider-reported total.
A daily rollup keeps Epoch and purpose after detailed Spans expire. The metrics
API compares two cohorts (model, provider, Agent, Project, conversation, Epoch,
purpose, Suite, time range), ranks bottlenecks and diffs Epochs with their token
delta. Prompt-cache effectiveness, tool-call quality, subscription quota and tool
API usage have their own views.

### System and Project learning

Learning reviews analyze bounded, redacted Main/Project run and tool evidence against
recorded Epochs. Findings retain exact source snapshots and attribution; recurrence
counts independent root runs. The analyzer has no tools and uses the spend gate.
The operator can turn eligible system findings into reviewed, revocable shared lessons.
Fresh Epochs capture that guidance for Main and Agents; a conversation takes up a
change to its prompt, guidance included, with its next message (ADR 0005). Main-specific lessons stay with Main.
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
and its own RushDino home; file writes are confined to them. Only allow-listed
tools run: `coding_agent`, `image` and `request_user_input` are blocked, and `bash`
runs Seatbelt-confined with the network denied, or not at all without Seatbelt.
Trials are metered under their own `experiment` spend origin, and the operator can
stop them. Saved Suites rerun versioned inputs, optionally on a
schedule, to watch for drift.

A Trial changes nothing live. The operator records the verdict; a blind model
judge is advisory only. From a winning Trial, two separate actions follow:
applying its file diff to the real Project with a three-way merge that reports
conflicts, or promoting its Variant to the live configuration through ADR 0004's
risk tiers. Skill switches and `USER.md` apply at once with a changelog entry and
revert; Main's prompt, tools, compaction and a profile's default model wait for approval.
Promotions take effect for new turns at their next Epoch boundary (ADR 0005).

### Skills

Skills use the Agent Skills format (`SKILL.md` with `name`, `description` and
optional `license`, `compatibility`, `metadata`, `allowed-tools`). The core
skills, including the software-development and Spec skills, are embedded in the
binary and installed into `~/.rushdino/skills/` at startup; an operator's edit to
an installed copy is kept. An embedded skill that ships `evals/suite.json` has it
seeded as that skill's Suite. A Project's pinned layer names the Spec skills; other
agents reach every skill through the skill index.

### Agent models and temperaments

An Agent's front-matter carries a `temperament` (given once, never changed) and
optionally a `model_tier` (`fast`, `balanced` or `deep`) or a pinned `model`.
When an Agent's delegated or inbox turn starts, `model_choice` resolves the model
against the provider selected for that run: the pinned name (checked against
the catalog when it is written), else the tier's model from `crates/providers/src/tier.rs`, else the
run's model. Synchronous delegates inherit their parent run's provider. A tier never crosses providers, and a local profile uses its own
model for every tier. A Project PM's inbox turns use its pinned model, else the
request's model, and ignore the tier. Plan nodes run on the engine's model and do
not read the Agent's tier.

Main's chat turns choose their model another way. `agent.model_selection = "manual"` (the
default) uses the model and reasoning effort picked in the chat picker. With `"auto"` and a
TypeSafe key, Jev answers two choice questions about the message (tier: `fast`, `balanced`
or `deep`; effort: `low`, `medium` or `high`) within two seconds, the tier resolves to a model
of the provider chosen in the chat picker, and the effort applies to that turn only. No key, an
error, a timeout or an answer outside those values uses that provider's seed model and effort
(ADR 0019). The app shows Auto, and a warning when the key is missing.

Each chat request carries its provider profile and optional model; the picker never writes
to shared configuration. Background work (inbox, cron, Plans, Telegram and background sessions)
runs on the Background provider: the profile of the last Main chat request that named one, read
from the run history, else the first profile that resolves. It is derived when each run starts
(`crates/server/src/background_choice.rs`); an Agent's pinned model or tier wins, otherwise Jev
picks the tier and effort within that profile, falling back to its seed model (ADR 0021). A Plan
pins the profile and model when it is created. A fresh installation has no synthetic local model: the server stays healthy
and the app asks the operator to connect a provider (ADR 0020).

## 3. Shared Soul, Identity, and Memory

Main carries RushDino's outward identity. Its prompt comes from `BOOTSTRAP.md`
(the first conversation) or `AGENTS.md`, plus the `USER.md` summary. `SOUL.md`,
`IDENTITY.md` and `MEMORY.md` are files Main reads through tools: `memory_search`
covers `MEMORY.md` and the daily notes, and `memory_write` updates them.

Specialists and Project PMs do not receive these files. Each keeps its own prompt,
workspace and task log, and reports through Main or its PM, so the user hears one
voice and the identity is not fragmented.

## 4. Specialist Agents

Specialists are focused workers inside the team. A new workspace starts with five:
review, research, planning, writing and code. Rex is the template of every
Project's PM.

Specialists should:

- have clear responsibilities
- be composable by the orchestrator
- be attributable in runtime traces
- report through Main or their PM, which carry the identity

Parallel execution is allowed, but the outward result must still feel coherent.

## 5. Action and Tool Surfaces

Tools and action surfaces are how RushDino actually does things.

Each Main, delegated and inbox turn starts with the scoped core tools and `tool_search`. The default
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

- web search and fetch, and image generation
- file and workspace operations, and shell commands
- memory and knowledge operations
- scheduling and Plans
- the Project Library and Specs
- tools from MCP servers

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

## 6. Operator Control Plane and Safety

RushDino is UI-first for operators.

The desktop app exposes:

- Chat with the Dino settings panel, and Plans with node attempts
- Automations, Agents, Skills, Brain (memory and the knowledge graph) and Learning
- Experiments, Machine, Channels (Telegram) and Metrics with token analytics
- Settings, the master switch and the daily spend caps

The `rushdino` CLI is the headless and recovery surface: bootstrap and service
control (`init`, `configure`, `start`, `stop`, `upgrade`, `downgrade`, `reset`,
`uninstall`), the kill switch, which works while the server is down, and, when
the app is unavailable, Plan, session, agent and cron commands. `health`,
`status` and `doctor` need the running server.

Documented commands (ADR 0006) share one contract catalog in
`crates/common/src/commands/catalog.json`: `rushdino <scope> <action>`,
`/api/commands/v1/*` and the agent `command` tool return the same versioned
envelope through one admission path. `exec.process` and `exec.script` run in
Seatbelt domains owned by a per-task Supervisor and report `sandbox_unavailable`
when that backend is not qualified. A domain reaches its own task's commands
only through the task channel it inherits at fd 3; no task credential is placed
in its environment or arguments.

Every invocation, execution, script call, artifact,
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

### Safety

- The master switch (kill switch) is durable, stops autonomous work and the
  confined execution domains, and can be set from the CLI with the server down.
- Tool calls and command tasks run without asking. When a TypeSafe key is set, Jev rates every
  shell command: a risky one waits for the user in a card in Main's chat and the rest run. When
  Jev cannot answer, a command the rule-based detector flags waits instead (ADR 0017). Agents
  otherwise ask the user only through `request_user_input` (ADR 0016).
- The `bash` tool runs under Seatbelt where it is available: it can write only in the agent's
  workspace, its Project's linked folders, the temp directories and package caches, and cannot touch the
  runtime's credentials or database; reads and the network stay open. Claude Code runs under the same
  fence. Where the fence cannot be applied, `/healthz` says so, Settings shows it Off, and every
  command that is not plainly read-only waits for the user (ADR 0018).
- Each agent has a tool scope; Main-only tools and tools blocked for Project teams
  are not delegated.
- Daily USD caps, global and per Project, apply to priced API-key calls (ADR 0015).
  Failing automations and Agents are paused automatically.
- The app starts the server on a loopback port with HMAC authentication and a secret
  made for that launch; a server without a config file binds to loopback.
- The security crate holds the HMAC authentication, endpoint rate limits, taint
  tracking, input validation, the audit log, workspace path confinement and task
  grants; known secrets are redacted from traces and command output.

### Processes and local state

The app launches `rushdino-server` and `rushdino-supervisor` from its bundle. The
server listens on a loopback port the app picks, with HMAC authentication and a
secret made for that launch. `rushdino start` runs the same server headless, on
port `28847` by default, as a launchd or systemd service. State lives in
`~/.rushdino` (or `RUSHDINO_HOME`): `config.toml`, `credentials.toml`, the SQLite
database, the workspace files (`SOUL.md`, `IDENTITY.md`, `USER.md`, `TOOLS.md`,
`AGENTS.md`, `MEMORY.md`, and daily notes under `memory/daily/`), `agents/`,
`skills/`, `documents/`, `workspaces/`, `logs/` and `projects/<id>/library/`, the
managed Library of each Project.

Provider sign-in starts a short-lived PKCE session on the local server. For
ChatGPT/Codex, the app binds loopback port `1455` before opening the browser,
validates the callback state, and sends the accepted callback to the server
over its authenticated API for token exchange and credential storage. The
listener closes on completion, cancellation, or timeout. OpenRouter uses the
same callback receiver on a free loopback port. Claude's hosted callback
supplies a code the operator pastes into the sign-in sheet.

## Reference Architecture

```text
Users
  |
  +--> Native macOS app      Telegram      rushdino CLI
          \                    |             /
           v                   v            v
            Local server (HTTP + chat WebSocket)
                       |
                       v
            Runtime / Orchestrator ----> Providers (LLM, web, image)
              |        |        \
              |        |         +--> Supervisor --> confined exec domains
              |        |
              |        +--> Main + Project PMs + Specialist team
              |
              +--> Tools / Files / Knowledge / MCP
              |
              v
   SQLite + ~/.rushdino files (audit, policy, state)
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

RushDino is a local AI workspace: one outward identity, Main, fronts persistent
Project PMs and specialist Agents who carry out the user's work across Projects on
the user's machine. The native macOS app is the operator surface; Telegram and the
`rushdino` CLI are secondary.

Future runtime, UI, memory and action-surface work should keep that shape.
