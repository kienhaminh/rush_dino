---
title: "Architecture"
---

RushDino is a single-operator place to chat with a team of bots: the operator talks
to Main (Dino) or directly to any teammate, and the team carries out the work on the host where the server runs — either the operator's own machine or a self-hosted remote host reached over HTTPS or Tailscale.
RushDino provides the local environment, tools, and safety boundary so Main and peer bots operate and self-manage autonomously without risking host integrity.
The core is chat with a team. [Spaces](features/spaces.md) organize files and preserve the team's deliverables on the server host.
[The glossary](glossary.md) defines the vocabulary; the
feature pages record each rule and why it exists. The code is the
implementation reference, so this file keeps only the shape and the rules.

## Overview

```mermaid
flowchart TD
  Clients["Desktop app (GPUI) · rushdino CLI"] -->|"HTTP + SSE (dictation: WebSocket)"| Server["RushDino server (local or remote)"]
  Server --> Runtime["Agent runtime"]
  Runtime --> Providers["Providers"]
  Providers --> Team["Main and its team"]
  Runtime --> Tools["Tools · Memory · MCP"]
  Runtime --> Store[("SQLite + RUSHDINO_HOME files")]
```

| Boundary | Owns |
| --- | --- |
| Video timeline (`crates/video/`) | Shared project model, validation, caption timing and transactional edits for the server and desktop. The desktop stages Space assets and uses FFmpeg for local preview and export. |
| Desktop app (`crates/desktop/`) | GPUI client for saved local and remote servers. The Mac app discovers a running CLI server over loopback and asks the operator to connect. The CLI owns its process and service. On supported non-Mac platforms, Desktop can also launch an app-bound server whose lifeline closes when Desktop exits. Remote connections use HTTPS, a saved device credential and a one-time connect code or tailnet pairing |
| Server | HTTP/SSE/WebSocket adapters (returning shared structured `code` and `retryable` errors), atomic runtime state, `WorkerSupervisor` background workers, provider resolution, Spaces (named storage or linked folders, one team chat per opened file), platform-decoupled channels, and background timers (idle compaction, Dreaming schedule, retention). A stop request (SIGTERM, SIGINT or a closed lifeline) takes the graceful shutdown path from the moment startup begins, before any port opens |
| Agent runtime | Turns, unified 4-layer tools with output secret redaction, team messaging, conversation completion, queues, cancellation, Background processes, Memory, Dreaming |
| Providers | LLM transports, first-content/semantic-idle deadlines, model catalog/tiers and subscription quotas; independent of Auth, with Claude and OpenAI OAuth resolving the pinned connection's current token through `TokenProvider` before each request |
| Auth | Provider subscription sign-in (OAuth), token refresh, and `CachedTokenSource` validated against `credentials.toml` `mtime` and size |
| Security | Authentication (HMAC), rate limiting, secret redaction/pattern registry, prompt-injection scanning, and runtime guardrail primitives |
| Common | Shared contracts, configuration, migrations and bundled assets |
| CLI | Headless bootstrap, service control and recovery; managed macOS/Linux launcher owns bounded health recovery and update-safe backend child replacement |

## Boundaries

Each boundary below names what it owns. The behaviour it implements is on the linked feature page.

### Providers and auth

OAuth credential refresh shares the cross-process configuration lock with configuration writers;
runtime snapshot loading releases that lock before resolving authenticated providers.
Rules: [Provider connections](features/models.md#provider-connections).

### State and storage

SQLite owns durable run, conversation, team, and mission state; workspace files own
instructions. Derived indexes and trace projections never
replace those sources of truth. A terminal assistant run settles an unfinished request-root
status and timer when the trace/run identity is unambiguous; child evidence stays intact.
The [workspace harness](features/tools-and-commands.md#harness) selects model-facing schemas from the permitted catalog for each turn. Dispatch checks calls independently.
Model-context inspection reads a bounded, redacted
request snapshot owned by its trace span, fetched only on demand; it does not
reconstruct historical model input from the current conversation or workspace.
Rules: [SQLite pool](features/operations.md#sqlite-pool), [Tracing](features/desktop-app.md#tracing).

A Space folder owns working documents. SQLite retains immutable source bytes, Result receipts, Knowledge revisions, access decisions and handoffs. A real trigger freezes the recipient’s applicable policies, Knowledge release and handoff revisions before the first model call. Publishing context for another bot writes these records without starting a turn. [Context Hub](features/spaces.md#context-hub)

A Space can mount one desktop-owned folder as `@local`. The server indexes relative metadata and binds device jobs to a grant and file revision. Both sides validate the active link for text reads and local video renders. Only the requesting bot and chat can retrieve their results through the tool. The desktop owns the folder identity, access token and byte operations. The server mission remains rooted in its server folder. See [Files on this computer](features/spaces.md#files-on-this-computer).

### Models

The server resolves the connection, model and effort before a turn starts. An explicit run selection takes precedence over inherited settings. The OpenAI catalog supplies the default for new connections. Live account discovery can select a different available model. The resolved choice stays fixed for the turn.
Rules: [Provider connections](features/models.md#provider-connections).

### Runs and progress

User-directed progress (`send_user`) is a durable notification intent tied to its current
run, never a model-selected destination. Canonical outcome publication and notification
intents commit together. Progress events project into the display transcript without entering the
model's assistant/tool-result sequence.
A run ends on a
model response with neither tool calls nor an output-limit stop. The harness owns
bounded output-limit continuation in that same run; it never dispatches interrupted
tool batches or replays earlier calls to recover. The tool-round budget permits a response to the
last allowed round, but no further tool execution; an over-budget tool request or
persistent repetition fails without a forced summary. Run status is not a required
closing message.
Rules: [One conversation](features/chat.md#one-conversation) (steering and cancellation), [Harness](features/tools-and-commands.md#harness).

### Background work

`AppState::start_background_workers` starts inbox dispatch and Dreaming once across state clones,
and provider replacement preserves that activation, including when a provider becomes
unavailable and reconnects.
Task diagnostics share the wake intervals in Usage. A persistent queue connects completed traces to [Dreaming investigations](features/memory.md#task-diagnostics-and-impact) and subsequent measurements. A single Dreaming run routes personal learning by bot and shares one budget across the team. Main synthesizes collective rules from nominations checked by the source bot. A single nomination can qualify in the same dream.
The [proposal history](features/memory.md#proposal-history) persists initial snapshots and subsequent decisions separately from expiring request traces. Skill installation records both images in a SQLite journal before replacing the file. Model trials run with simulated actions and no host tools. Runtime exposures bind later measurements to the exact revision used during each task.
Dreaming and idle maintenance operate silently on durable SQLite state without waking sleeping bots,
sending inbox messages, or invalidating hot prompt caches.
Event triggers, recurring routines and Main's Board follow-ups wake bots through the durable inbox.
Main's installation-wide heartbeat checks queued deadlines on the dispatcher and runs scoped checks on background workers.
Explicit operator cancellation and undo remain authenticated domain operations, not automatic side effects.
Rules: [The core](#the-core), [Dreaming](features/memory.md#dreaming), [Sleep, wake, and event triggers](features/team.md#sleep-wake-and-event-triggers).

### Context maintenance

Main and peers share a deterministic prompt builder. Provider adapters own model-specific request fields. Tool schemas describe actions and the runtime enforces permissions. Explicit operator instructions and scoped policies remain in context; learned material, skills and the team roster are discovered on demand. The bot chooses how to accomplish the task within those limits.

The server schedules system-wide idle context maintenance; the agent runtime owns
eligibility, conversation serialization and atomic context persistence. Reusable context owners share a runtime-owned context lock with maintenance.
Idle maintenance defaults to 45 minutes without a minimum context occupancy.
A successful compaction durably invalidates older occupancy measurements and
preserves transcripts.
Rules: [Live deterministic system prompt](features/context.md#live-deterministic-system-prompt).

### Runtime guardrails

Bots run routine commands autonomously. On supported hosts, Seatbelt on macOS and Landlock on Linux restrict writes by bot shells and protect private runtime state. The server checks outbound proxy traffic against known and granted hosts, reviews requests to widen access, and brokers Git and GitHub commands. Pinned Space missions keep their own stricter write scope. See [Safety](features/safety.md) for platform limits and exceptions.

- **Execution boundaries**: In-process domain tools enforce their domain and path rules directly in Rust (`ToolExecutionContext`, Space safe file readers). When a mission is workspace-fenced, shell execution binds `cwd` inside the mission workspace and `mission_folders::until_retired` cancels active runs and stops registered background processes when a mission is deleted.
- **Data & secret hygiene**: Prompt-injection scanning and request size/rate/HMAC limits guard inbound entrypoints; `SecretRedactor` and `PatternRegistry` scrub credentials from trace excerpts and command outputs before persistence or display.
- **Group chat.** The server and `group_chat` use the same group store. An operator post and its recipient inbox messages commit together. Each `system:group` wake links to its source message and root request. Completion records the bot reply, any bounded handoffs, and the processed state together. The shared transcript is separate from each bot's execution history. See [group chats](features/team.md#group-chats).
- **Outside channels.** The harness filters the tool definitions for each turn using the channel and the current sender’s receipt. It checks arguments and the live origin again before executing private actions. Telegram checks outgoing content before delivery.
- **Strict operator surface**: The HTTP API and `rushdino` CLI are strictly Operator-only.
Rules: [Safety](features/safety.md), [Team messaging](features/team.md#peer-messaging).

### Display feed

The conversation domain owns the display transcript: sent messages retain
their identity across completion, separately from model context.
The agent's display reader owns transaction-consistent transcript projection and
durable invalidations. The server combines it with live-input revisions and
signed cursors; the desktop app merges delta identities and pages without replacing the
live cursor. This feed is a
display synchronization boundary, not a second event runtime or an execution
replay log.
Rules: [Display feed](features/chat.md#display-feed); desktop rules: [DESIGN_RULES.md](../DESIGN_RULES.md).

Windows: [Windows](features/operations.md#windows).

## Rules

- **Each conversation has one voice.** Work that goes through Main comes back as
  Main's answer.
- **Runtime first.** Make important behavior visible in durable runtime state and
  events; interrupted effects stay unknown until reconciled, never replayed blindly.
- **Memory is product state.** Identity and Memory have explicit ownership
  and refresh rules.
- **Safety is structural.** Guardrails and execution boundaries live in Runtime Server
  admission and execution contracts, not in prompts.
  Development scripts also separate verification from destructive or external effects;
  their explicit-scope guards are not an authorization system.
- **Lean core.** The core owns chat with a team: continuity, safety and
  operability. See [The core](#the-core) and [Spaces](features/spaces.md).
- **Logic lives in domain functions.** Tools, CLI commands and HTTP routes
  are adapters. See [Domain functions](features/tools-and-commands.md#domain-functions).

## Direction

The desktop app and local server come first. The core is chat with a team and nothing else; Spaces are
named places to keep the team's work. Chat must feel immediate, and
background work must not slow it.

### The core

- **The core.** One Main bot the operator chats with, any bots the operator adds to the team, and what chat cannot run without: conversations, the agent runtime and team messaging, model providers, runtime guardrails, Background processes, tracing and metrics, Memory, Dreaming, skills, settings, dictation, image generation through the CLI and the operator's apps, and a browser tab per bot in the operator's own Chrome. A new install starts with Main alone.
- **Nothing else is in the core,** not even behind a flag. A capability outside it is a skill, or a kind of file in a Space.
- **How work is done.** The operator works with the team through chat and `message_agent`. Agents edit files and run commands in their own workspace and run servers as Background processes. Dreaming, idle compaction and retention run on internal timers, not on a scheduler the operator programs.
- **One install-wide scope.** Memory, Dreaming and runtime guardrails belong to the core and have one scope for the install. Every Space and every teammate shares them; no Space has its own.
- **Safety is owned by the core.** One safety authority serves chat, team messaging work and background work, and a Space cannot replace or narrow it. Refreshing a provider does not end the lifetime of Background processes. Stopping work: [Runaway work](features/safety.md#runaway-work).
- **Building the core does not start background work.** Recovering state and making chat ready is separate from dispatching inbox work and scheduling Dreaming; only the serving entry point starts those.
- **Spaces own the team's deliverables.** Each Space has a stable ID and either a server-managed storage directory or an existing folder the operator links. Coding and research produce files in the chosen Space, with file kinds and viewers provided by the server and desktop. See [Spaces](features/spaces.md).
- **The operator talks to Main by default.** Main starts a conversation, routes work and brings teammate results together.
- **Single-operator runtime, local or self-hosted.** Each install belongs to one operator and keeps its runtime, SQLite store and workspaces on that host (local machine, Linux VPS, or persistent-volume container such as Railway). Remote access goes through the server's remote port, which admits only the operator's registered desktops (one-time connect code, a key per desktop, the certificate pinned by the code), or over the operator's private Tailscale tailnet; never a shared multi-tenant hosted loop.
- **Bot identity.** SQLite stores one immutable UUID per bot in `bots.id`. A short `slug` addresses the bot. UUIDs are unique across bot lifetimes. See [Team](features/team.md#definitions-rules-and-sessions).
- **Database compatibility.** The first release starts a new [SQLite migration history](features/operations.md#sqlite-pool). Later releases append migrations to that history.

Why: the operator wants one product that is as quick to talk to as a thin chat client. A module that does not serve that chat makes it slower and harder to reason about. A small core is built and made fast first.

### Fast local chat

- **Chat is how the operator works with the team.** The operator talks to Main and gets the answer in the same sitting. Team messaging uses the same harness and trace store and gets no second runtime.
- **Speed is a requirement of chat, judged at the operator's screen:** time to the first visible sign of work, time to the final answer, and an app that stays responsive with a long history or a long run in progress. `scripts/benchmark.py` measures; it sets no pass/fail budget yet. A budget is recorded here once a measured baseline exists, not before.
- **Background work never slows chat.** An operator-present turn is not made to wait on delegated or maintenance work. Whether that needs an admission rule is decided by measuring contention first; none is added on assumption.
- **Reliability is part of speed.** A stalled stream, a hung backend or a truncated answer costs the operator more time than a slow one, so each is detected and recovered before the operator has to notice.
- **A provider stream that stops making progress fails the run.** Missing first content and stalled content are told apart, each with a deadline long enough for slow models; heartbeats and empty events do not count as progress. The failure releases the conversation and keeps delivered messages and completed effects. The operator may send a new turn; no request or tool is replayed automatically.

#### Evidence

The ideas below come from static inspection of the Reason and Grok Bot desktop builds in November 2026. Both run their agent loop remotely, so their loop, prompt, compaction and model routing were visible only as API descriptions, wire schemas, error names and flag names, never as running code. Items marked *described* rest on that weaker evidence and are tried behind a benchmark or eval before they are kept. Items marked *observed* were read in shipped local code.

A December 2026 review of Grok Bot desktop 1.11.1 examined 15 selected renderer modules. The client separates role instructions, learned rules, skills, automation settings and access controls. The [bot guide](https://docs.grok.com/grok-bot/bots) describes assigning durable responsibilities through chat. The [security overview](https://docs.grok.com/grok-bot/security) describes separate controls for local execution and risky actions. This evidence does not reveal the remote prompt or authorization implementation. RushDino uses [role instructions and reporting lines](features/team.md#definitions-rules-and-sessions) for lasting duties. In a direct desktop conversation the operator can ask any bot to create, edit or delete other peers. Main retains control of reporting lines, model and inbox settings, pause recovery and channel roles. Telegram excludes both management tools, including in paired DMs. The runtime checks the caller and current scope at execution.

#### Adopted

Not built; [tech-debt.md](tech-debt.md) lists each gap. A built item is decided in its owning section, not here.

1. **macOS desktop credentials.** RushDino uses an owner-only local credential file. *Observed*: a non-extractable device key held in the keychain. Owner: [Operator-only HTTP](features/safety.md#operator-only-http).
2. **The chat message list renders only what is near the viewport.** *Observed*: a hand-built windowed list. Owner: [Workspace](features/desktop-app.md#workspace).
3. **The system prompt uses the longer Anthropic cache lifetime** if a benchmark shows fewer cache misses across idle gaps. *Described*. Owner: [Cross-turn prompt caching](features/context.md#cross-turn-prompt-caching).

#### Open questions

- **Steering work that Main has delegated.** Main's own run can be steered, also on a Space file's chat. Whether and how the operator steers a teammate's delegated work in progress is undecided.
- **Retry, rewind and fork for work in progress.**
- **Summarising ahead of the compaction threshold,** so compaction does not stall a turn. Worth a benchmark only if compaction shows up in measured turn latency.

#### Not adopted

- **A shared multi-tenant hosted agent loop or public cloud API,** and with it starting a machine early to hide its boot time. RushDino stays single-operator and self-hosted (on the operator's machine or their own server); multi-tenant hosted runtimes are what it rejects.
- **A client-side send journal for offline use.** The desktop app and the server share a machine or a private tailnet; a send that fails is shown as failed.
- **Parsing shell commands to decide approval,** which would add a parser dependency, and **a per-action permission ladder**.
- **Switching providers when one fails.** A failed call is not retried on another provider, and a pinned or custom profile fails rather than switching accounts. The only fallback is the documented order among the operator's own official accounts when resolving the default.
- **Desktop-shell techniques** (code caches, staged bundles, helper apps, a bundled updater): they belong to an Electron client RushDino does not have.

Why: the operator wants RushDino to feel as quick as a thin chat client. Both compared products get there by moving the loop off the machine; RushDino keeps it local, so it earns the same feel in the local layer: less data moved per turn, faster detection of stalls, and delegated and maintenance work that stays out of chat's way. Ordering puts acknowledged debt first, because those gaps are already known to hurt and need no new decision. Evidence that was only described is tested before it is trusted.
