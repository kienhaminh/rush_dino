---
title: "Architecture"
---

RushDino is a single-operator place to chat with a team of bots: the operator talks
to Main (Dino) or directly to any teammate, and the team carries out the work on the host where the server runs — either the operator's own machine or a self-hosted remote host reached over Tailscale.
RushDino provides the local environment, tools, and safety boundary so Main and peer bots operate and self-manage autonomously without risking host integrity.
Nothing outside chat with a team is in the core; Spaces extend it with
modules of their own ([Spaces](features/spaces.md) says which parts are built).
[The glossary](glossary.md) defines the vocabulary; the
feature pages record each rule and why it exists. The code is the
implementation reference, so this file keeps only the shape and the rules.

## Overview

```mermaid
flowchart TD
  Clients["Web app · Desktop (GPUI) · macOS app · rushdino CLI"] -->|"HTTP + SSE (dictation: WebSocket)"| Server["RushDino server (local or remote)"]
  Server --> Runtime["Agent runtime"]
  Runtime --> Providers["Providers"]
  Providers --> Team["Main and its team"]
  Runtime --> Tools["Tools · Memory · MCP"]
  Runtime --> Store[("SQLite + RUSHDINO_HOME files")]
```

| Boundary | Owns |
| --- | --- |
| Web app (`web/`) | Primary operator surface; origin-scoped browser storage holds a session started by a one-time launch link. The web listener or dev gateway admits explicit session credentials as the operator; API signing and provider secrets stay server-side |
| Desktop app (`crates/desktop/`) | Cross-platform GPUI desktop client; connects to a remote RushDino server over Tailscale (via saved server profiles and OS keychain credentials, or `RUSHDINO_URL`) or launches its own `rushdino start --foreground` server when installed locally. A server it launches lives only as long as the desktop process: it holds a lifeline the desktop keeps open and shuts down gracefully once that closes, however the desktop ended (quit, signal, kill or crash). Servers started any other way never watch a lifeline |
| macOS app (`macos/`) | Optional SwiftUI native client; launches its own local server |
| Server | HTTP/SSE/WebSocket adapters, provider resolution, the web host and background timers (idle compaction, Dreaming schedule, retention). A stop request (SIGTERM, SIGINT or a closed lifeline) takes the graceful shutdown path from the moment startup begins, before any port opens |
| Agent runtime | Turns, team messaging, conversation completion, queues, cancellation, tools, Background processes, Memory, Dreaming |
| Providers | LLM transports, first-content/semantic-idle deadlines, model catalog/tiers and subscription quotas; Claude OAuth asks Auth for the pinned connection's current token before each request |
| Auth | Provider subscription sign-in (OAuth) and token refresh |
| Security | Authentication, policy, the shell fence (`confinement`), shell danger rating |
| Common | Shared contracts, configuration, migrations, Jev and bundled assets |
| CLI | Headless bootstrap, service control and recovery; managed macOS/Linux launcher owns bounded health recovery and update-safe backend child replacement |

## Boundaries

Each boundary below names what it owns. The behaviour it implements is on the linked feature page.

### Providers and auth

OAuth credential refresh shares the cross-process configuration lock with configuration writers;
runtime snapshot loading releases that lock before resolving authenticated providers.
Rules: [Provider connections](features/models.md#provider-connections).

### State and storage

SQLite owns durable run, policy and approval state; workspace files own
instructions. Derived indexes and trace projections never
replace those sources of truth. A terminal assistant run settles an unfinished request-root
status and timer when the trace/run identity is unambiguous; child evidence stays intact.
Model-context inspection reads a bounded, redacted
request snapshot owned by its trace span, fetched only on demand; it does not
reconstruct historical model input from the current conversation or workspace.
Rules: [SQLite pool](features/operations.md#sqlite-pool), [Tracing](features/web-app.md#tracing).

### Models

Main resolves its default model and agent runtime configuration through one fallible
resolver; a failed resolution never selects a stale fallback; Chat's Auto choice uses that resolver by default.
Each bot's model and effort are set when it is created or edited; nothing routes them per turn.
Rules: [Provider connections](features/models.md#provider-connections).

### Runs and progress

User-directed progress (`send_user`) is a durable notification intent tied to its current
run, never a model-selected destination. Canonical outcome publication and notification
intents commit together. Progress events project into the web transcript without entering the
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
Approval and undo
remain explicit authenticated domain operations, not automatic side effects.
Rules: [The core](#the-core), [Dreaming](features/memory.md#dreaming).

### Context maintenance

The server schedules system-wide idle context maintenance; the agent runtime owns
eligibility, conversation serialization and atomic context persistence. Reusable context owners share a runtime-owned context lock with maintenance.
Idle maintenance defaults to 45 minutes without a minimum context occupancy.
A successful compaction durably invalidates older occupancy measurements and
preserves transcripts.
Rules: [Live deterministic system prompt](features/context.md#live-deterministic-system-prompt).

### Shell review

Automatic shell reviews go through the TypeSafe connection. Risk and operator authorization are separate judgments; the runtime enforces the policy
floor. Trace spans project review records for inspection.
In-process domain tools enforce their own domain and path rules directly in Rust via `ToolExecutionContext` without shell access; `bash` and `background_process` remain subject to shell confinement and review, while plainly read-only shell commands run at once under the deterministic read-only path.
Auto Review is risk-tiered: ordinary bounded workspace work, including
covered cleanup, can proceed without repeated confirmation. High-risk actions keep
stricter evidence thresholds. Reference-only action
candidates let Jev resolve confirmations; matching a past action never supplies permission.
Rules: [Command review](features/safety.md#command-review), [Security levels](features/safety.md#security-levels).

### Approvals and recovery

Detached shell owners preserve in-flight shell calls across server replacement; idempotent
process-start receipts prevent duplicate launches.
The shell execution owner serializes shared temp writes within one runtime home, across
server and detached-worker processes. Workspace-only fences outside temp remain independent.
Agent backend operations execute directly in-process via `ToolExecutionContext` without
holding shell temp locks, while the HTTP API and `rushdino` CLI remain strictly Operator-only.
Mutations retain host Security approval enforcement and run cancellation, and pending approval
checkpoints remain durable execution state rebuilt per model request rather than prompt text
or compaction summaries.
Rules: [Approvals](features/safety.md#approvals), [Team messaging](features/team.md#peer-messaging).

### Display feed

The conversation domain owns the web's display transcript: sent messages retain
their identity across completion, separately from model context.
The agent's display reader owns transaction-consistent transcript projection and
durable invalidations. The server combines it with live-input revisions and
signed cursors; web and macOS merge delta identities and pages without replacing the
live cursor. This feed is a
display synchronization boundary, not a second event runtime or an execution
replay log.
Rules: [Display feed](features/chat.md#display-feed); web components: `DESIGN.md`.

Windows: [Windows](features/operations.md#windows).

## Rules

- **Each conversation has one voice.** Work that goes through Main comes back as
  Main's answer.
- **Runtime first.** Make important behavior visible in durable runtime state and
  events; interrupted effects stay unknown until reconciled, never replayed blindly.
- **Memory is product state.** Identity and Memory have explicit ownership
  and refresh rules.
- **Safety is structural.** Policy and execution scope live in admission and
  execution contracts, not in prompts. The operator's run security level travels
  with delegated work; Full Access explicitly removes shell confinement.
  Development scripts also separate verification from destructive or external effects;
  their explicit-scope guards are not an authorization system.
- **Lean core.** The core owns chat with a team: continuity, safety and
  operability. See [The core](#the-core) and [Spaces](features/spaces.md).
- **Logic lives in domain functions.** Tools, CLI commands and HTTP routes
  are adapters. See [Domain functions](features/tools-and-commands.md#domain-functions).

## Direction

The web app and local server come first; the macOS app follows once the web is
stable. The core is chat with a team and nothing else; Spaces extend
it without the core importing them. Chat must feel immediate, and
background work must not slow it.

### The core

- **The core.** One Main bot the operator chats with, any bots the operator adds to the team, and what chat cannot run without: conversations, the agent runtime and team messaging, model providers, safety and the shell fence, Background processes, tracing and metrics, Memory, Dreaming, skills, settings, dictation, image generation through the CLI, the `machine` commands and the operator's apps. A new install starts with Main alone.
- **Nothing else is in the core,** not even behind a flag. A capability outside it is a Space or a skill.
- **How work is done.** The operator works with the team through chat and `message_agent`. Agents edit files and run commands in their own workspace and run servers as Background processes. Dreaming, idle compaction and retention run on internal timers, not on a scheduler the operator programs.
- **One install-wide scope.** Memory, Dreaming and the shell security level belong to the core and have one scope for the install. Every Space and every teammate shares them; no Space has its own.
- **Safety is owned by the core.** One safety authority serves chat, team messaging work and background work, and a Space cannot replace or narrow it. Refreshing a provider does not end the lifetime of Background processes. Stopping work: [Runaway work](features/safety.md#runaway-work).
- **Building the core does not start background work.** Recovering state and making chat ready is separate from dispatching inbox work and scheduling Dreaming; only the serving entry point starts those.
- **A Space that needs a capability outside the core brings its own.** Unattended work, a channel outside the app, document search or any other such capability is a new decision.
- **Spaces extend the core.** What a Space is and what is built: [Spaces](features/spaces.md).
- **The operator talks to Main by default.** Main starts a conversation, routes work and brings teammate results together. Opening a direct chat with any bot is planned, not built.
- **Single-operator runtime, local or self-hosted over Tailscale.** Each install belongs to one operator and keeps its runtime, SQLite store and workspaces on that host (local machine, Linux VPS, or persistent-volume container such as Railway). Remote access goes only over the operator's private Tailscale tailnet, never the public internet and never a shared multi-tenant hosted loop.
- **Development data is disposable.** Until a release, tables that no feature uses may be dropped without a compatibility migration.

#### Open questions

- **Whether direct chats with any bot are built before Spaces.**

Why: the operator wants one product that is as quick to talk to as a thin chat client. A module that does not serve that chat makes it slower and harder to reason about. A small core is built and made fast first.

### Fast local chat

- **Chat is how the operator works with the team.** The operator talks to Main and gets the answer in the same sitting. Team messaging uses the same harness and trace store and gets no second runtime.
- **Speed is a requirement of chat, judged at the operator's screen:** time to the first visible sign of work, time to the final answer, and an app that stays responsive with a long history or a long run in progress. `scripts/benchmark.py` measures; it sets no pass/fail budget yet. A budget is recorded here once a measured baseline exists, not before.
- **Background work never slows chat.** An operator-present turn is not made to wait on delegated or maintenance work. Whether that needs an admission rule is decided by measuring contention first; none is added on assumption.
- **Reliability is part of speed.** A stalled stream, a hung backend or a truncated answer costs the operator more time than a slow one, so each is detected and recovered before the operator has to notice.
- **A provider stream that stops making progress fails the run.** Missing first content and stalled content are told apart, each with a deadline long enough for slow models; heartbeats and empty events do not count as progress. The failure releases the conversation and keeps delivered messages and completed effects. The operator may send a new turn; no request or tool is replayed automatically.

#### Evidence

The ideas below come from static inspection of the Reason and Grok Bot desktop builds in November 2026. Both run their agent loop remotely, so their loop, prompt, compaction and model routing were visible only as API descriptions, wire schemas, error names and flag names, never as running code. Items marked *described* rest on that weaker evidence and are tried behind a benchmark or eval before they are kept. Items marked *observed* were read in shipped local code.

#### Adopted

Not built; [tech-debt.md](tech-debt.md) lists each gap. A built item is decided in its owning section, not here.

1. **An agent's shell starts from a scrubbed environment,** so shell and git startup files cannot change what a command does; then the fence stops reads of secrets outside the workspace. *Observed*: a deny-by-default profile with network denied and startup files pointed at `/dev/null`. RushDino keeps its allow-by-default fence for ordinary work and narrows it; it does not switch ordinary shells to deny-by-default. Owner: [Write fence](features/safety.md#write-fence).
2. **The operator secret moves to the OS keychain on macOS,** so reading a file is no longer enough to sign as the operator. *Observed*: a non-extractable device key held in the keychain. Owner: [Operator authentication](features/safety.md#operator-authentication).
3. **The chat message list renders only what is near the viewport.** *Observed*: a hand-built windowed list. Owner: [Workspace](features/web-app.md#workspace).
4. **Failures carry a stable code that says whether retrying can help,** shared by the server, CLI and web, so a client retries or stops without reading prose. *Observed*: one error list used by every process. RushDino's refusal codes are the starting point; this extends them, it does not add a second scheme. Owner: [Domain functions](features/tools-and-commands.md#domain-functions).
5. **The system prompt uses the longer Anthropic cache lifetime** if a benchmark shows fewer cache misses across idle gaps. *Described*. Owner: [Cross-turn prompt caching](features/context.md#cross-turn-prompt-caching).

#### Open questions

- **Steering work that Main has delegated.** Main's own run can be steered. A Space has no conversation of its own, so whether and how the operator steers a Space teammate's work in progress is undecided.
- **Retry, rewind and fork for work in progress.**
- **Summarising ahead of the compaction threshold,** so compaction does not stall a turn. Worth a benchmark only if compaction shows up in measured turn latency.

#### Not adopted

- **A shared multi-tenant hosted agent loop or public cloud API,** and with it starting a machine early to hide its boot time. RushDino stays single-operator and self-hosted (local or private Tailscale server); multi-tenant hosted runtimes are what it rejects.
- **A client-side send journal for offline use.** The web client and the server share a machine or a tailnet; a send that fails is shown as failed.
- **Parsing shell commands to decide approval,** which would add a parser dependency, and **a per-action permission ladder** in place of the three security levels.
- **Switching providers when one fails.** A failed call is not retried on another provider, and a pinned or custom profile fails rather than switching accounts. The only fallback is the documented order among the operator's own official accounts when resolving the default.
- **Desktop-shell techniques** (code caches, staged bundles, helper apps, a bundled updater): they belong to an Electron client RushDino does not have.

Why: the operator wants RushDino to feel as quick as a thin chat client. Both compared products get there by moving the loop off the machine; RushDino keeps it local, so it earns the same feel in the local layer: less data moved per turn, faster detection of stalls, and delegated and maintenance work that stays out of chat's way. Ordering puts acknowledged debt first, because those gaps are already known to hurt and need no new decision. Evidence that was only described is tested before it is trusted.
