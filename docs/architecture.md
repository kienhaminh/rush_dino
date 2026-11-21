---
title: "RushDino Architecture"
---

RushDino is a local place to chat with a team of bots: the operator talks
to Main (Dino), and the team carries out the work on the operator's own machine.
Nothing outside chat with a team is in the core. Planned:
the operator can talk to a teammate directly, and Spaces extend the core with
modules of their own; neither is built. [the glossary](glossary.md) defines the vocabulary; the
feature pages record each rule and why it exists. The code is the
implementation reference, so this file keeps only the shape and the rules.

## The system at a glance

```mermaid
flowchart TD
  Clients["Web app · macOS app · rushdino CLI"] -->|"HTTP + SSE (dictation: WebSocket)"| Server["Local server"]
  Server --> Runtime["Agent runtime"]
  Runtime --> Providers["Providers"]
  Providers --> Team["Main and its team"]
  Runtime --> Tools["Tools · Memory · MCP"]
  Runtime --> Store[("SQLite + RUSHDINO_HOME files")]
```

| Boundary | Owns |
| --- | --- |
| Web app (`web/`) | Primary operator surface; origin-scoped browser storage holds a session started by a one-time launch link. The web listener or dev gateway admits explicit session credentials as the operator; API signing and provider secrets stay server-side |
| macOS app (`macos/`) | Optional native client; launches its own local server |
| Server | HTTP/SSE/WebSocket adapters, provider resolution, the web host and background timers (idle compaction, Dreaming schedule, retention) |
| Agent runtime | Turns, delegation, conversation completion, queues, Epochs, cancellation, tools, Background processes, Memory, Dreaming |
| Providers | LLM transports, first-content/semantic-idle deadlines, model catalog/tiers and subscription quotas; Claude OAuth asks Auth for the pinned connection's current token before each request |
| Auth | Provider subscription sign-in (OAuth) and token refresh |
| Security | Authentication, policy, the shell fence (`confinement`), shell danger rating |
| Common | Shared contracts, configuration, migrations, Jev and bundled assets |
| CLI | Headless bootstrap, service control and recovery; managed macOS/Linux launcher owns bounded health recovery and update-safe backend child replacement |

## Boundaries

### Providers and auth

Anthropic owns its native response blocks; the agent preserves them through tool rounds,
checkpoints and transcript storage, while display feeds omit the opaque payload. OAuth
credential refresh shares the cross-process configuration lock with configuration writers.
Auth owns an in-flight rotation through persistence independently of caller cancellation;
runtime snapshot loading releases that lock before resolving authenticated providers.

### State and storage

SQLite owns durable run, policy and approval state; workspace files own
instructions. Derived indexes and trace projections never
replace those sources of truth. A terminal assistant run settles an unfinished request-root
status and timer when the trace/run identity is unambiguous; child evidence stays intact.
The common SQLite pool never reuses a connection with an abandoned transaction after cancellation.
Model-context inspection reads a bounded, redacted
request snapshot owned by its trace span, fetched only on demand; it does not
reconstruct historical model input from the current conversation or workspace.

### Models and routing

Main resolves its default model and agent runtime configuration through one fallible
resolver; a failed resolution never selects a stale fallback.
Chat's Auto choice uses that resolver by default. Opt-in model/effort routing freezes its baseline and roster at admission, selects at lane activation, and durably records the applied pair before inference. Admission excludes Terra/Luna candidates below medium without rewriting the baseline or manual choices. Automatic switching preserves the current context and Epoch; explicit browser choices bypass routing. Steering and approval recovery retain the Run's applied pair.
Routing Choice matches the operator's suitability descriptions; an independent Noul gates scope clarity. Neither judgment measures downstream model capability.

### Runs, progress and transcript

User-directed progress (`send_user`) is a durable notification intent tied to its current
run, never a model-selected destination. Canonical outcome publication and notification
intents commit together. Progress events project into the web transcript without entering the
model's assistant/tool-result sequence.
The conversation domain also owns the web's display transcript: sent messages retain
their identity across completion, separately from model context. A run ends on a
model response with neither tool calls nor an output-limit stop. The harness owns
bounded output-limit continuation in that same run; it never dispatches interrupted
tool batches or replays earlier calls to recover. The tool-round budget permits a response to the
last allowed round, but no further tool execution; an over-budget tool request or
persistent repetition fails without a forced summary. Run status is not a required
closing message.

### Steering and cancellation

The runtime owns operator Steering requests for the active Main run, distinct from
the queue of new turns. Durable admission and completion share a serialization
boundary so the model cannot finish with accepted steering unread. Steering
preserves completed effects and frozen authority; cancellation closes in-flight
model requests and suppresses late completion output without removing messages
already delivered.

### Startup and background work

Safety belongs to the core runtime. Bootstrap loads it once and preserves the
lifetimes of caller tokens and background processes across provider refreshes. Core app construction
recovers interrupted effects and prepares chat without starting inbox dispatch or
Dreaming; `AppState::start_background_workers` starts them once across state clones,
and provider replacement preserves that activation, including when a provider becomes
unavailable and reconnects.
Dreaming starts only from the overnight/idle scheduler; its web surface reads logs
and proposals without starting runs or making review decisions. Approval and undo
remain explicit authenticated domain operations, not automatic side effects.

### Context maintenance

The server schedules system-wide idle context maintenance; the agent runtime owns
eligibility, conversation serialization and atomic context persistence. Reusable context owners share a runtime-owned context lock with maintenance;
agent prompt bindings stay with their execution owner.
Idle maintenance defaults to 45 minutes without a minimum context occupancy.
A successful compaction durably invalidates older occupancy measurements.
Pending prompt changes apply automatically to idle local user conversations and
after Dreaming. The runtime serializes refresh with
turns and transactionally defers active work; it preserves
transcripts, historical Epochs, and agent-owned or frozen bindings. The authenticated
explicit refresh endpoint remains for tooling, with owned-conversation admission.

### Shell review

Automatic shell reviews use typed Jev decisions through the TypeSafe connection,
independently of generative chat providers and optional harness Jev features. They
persist their redacted action evidence, validated decision signals and result in SQLite.
Risk and operator authorization are separate judgments; the runtime enforces the policy
floor and requires the result to be saved before execution. Trace spans project those
records for inspection; failed or interrupted review never grants permission.

Under shell confinement, recognized CLI observations and help use the deterministic
read-only shell path; API authorization still applies. Unknown CLI actions or options
remain subject to normal review.

Auto Review uses risk-tiered authorization: ordinary bounded workspace work, including
covered cleanup, can proceed without repeated confirmation. High-risk actions keep
stricter evidence thresholds and critical actions remain denied. Reference-only action
candidates let Jev resolve confirmations; matching a past action never supplies permission. Uncertain judgments enter the
same operator approval boundary as Standard; clear violations and review failures
remain blocked. The operator approves the full pending command and working directory,
not a general grant.

### Approvals and recovery

Main and delegated approvals suspend a durable call chain at its pending tool boundary.
One recoverable turn may run several delegations together; the chain keeps every sibling.
Recovery reserves the original conversation lane and reuses completed tool results.
Detached shell owners preserve pending CLI calls across server replacement; idempotent
process-start receipts prevent duplicate launches. A claimed execution with an uncertain
outcome is never automatically replayed. Full Access shells stay outside that chain.
The shell execution owner serializes shared temp writes within one runtime home, across
server and detached-worker processes. Workspace-only fences outside temp remain independent.
Literal run-wait tool calls use the authorized runtime without a shell, so an observer does
not hold temp while the run it follows needs that scope.
Literal catalog Run calls likewise preserve the authenticated Caller and execute through
their domain owners. Mutations retain the shell approval policy and run cancellation. Their
private canonical requests are execution state, not skill instructions or compaction summaries;
pending projections are rebuilt for each model request.

### Web display feed

Web screens compose the shadcn design-system components in `web/src/components/ui/`.
Those components own appearance and variants; screens own layout. The web lint
gate enforces this boundary and semantic theme colors ([the design system](design.md)).
The agent's display reader owns transaction-consistent transcript projection and
durable invalidations. The server combines it with live-input revisions and
signed cursors; web and macOS merge delta identities and pages without replacing the
live cursor. An authenticated, conversation-scoped SSE stream wakes that reader;
it carries no transcript or applied cursor and never admits work. HTTP still
owns mutations, and delta polling covers a disconnected stream. This feed is a
display synchronization boundary, not a second event runtime or an execution
replay log. There is no chat WebSocket; the separate dictation WebSocket carries
bidirectional audio only.
Agent identity uses client-rendered initials. The branded Dino mascot is separate.

### Windows

Windows shares the Rust runtime and web app, with a native
Scheduled Task service adapter. The shell fence remains unavailable on Windows;
WSL2 is an optional Linux runtime path.

## Architectural rules

Production startup fixes endpoint admission quotas. Relaxed integration quotas
require a Cargo-gated AppState builder called by a separate test executable;
production entry points cannot select them.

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
  operability. Nothing outside it lives in the core, not even behind a
  flag. A capability that needs one is a Space or a skill; a Space
  is a planned module that connects through one contract and that the core
  never imports. Spaces share one Main and one database and exchange data only
  through that contract. None is built.
- **Logic lives in domain functions.** Tools, CLI commands and HTTP routes
  are adapters: they parse input, resolve the caller, call one
  domain function and format its result. Adapters hold no rules and never call
  another adapter.
  The command catalog keeps only `catalog`, `system`, `machine` and `run` commands.
  Run owns admission deduplication and fresh observation. Command completion and Run outcome remain separate.

## Direction

The web app and local server come first; the macOS app follows once the web is
stable. The core is chat with a team and nothing else; Spaces, if built, extend
it without the core importing them. Chat must feel immediate, and
background work must not slow it.

## Direction rules

### The core is chat with a team; Spaces are planned

- **The core.** One Main bot the operator chats with, any bots the operator adds to the team, and what chat cannot run without: conversations, the agent runtime and delegation, model providers, safety and the shell fence, Background processes, tracing and metrics, Memory, Dreaming, skills, settings, dictation, image generation through the CLI, the `machine` commands and the operator's apps. A new install starts with Main alone.
- **Nothing else is in the core,** not even behind a flag. A capability outside it is a Space or a skill.
- **How work is done.** The operator works with the team through chat and `delegate`. Agents edit files and run commands in their own workspace and run servers as Background processes. Dreaming, idle compaction and retention run on internal timers, not on a scheduler the operator programs.
- **One install-wide scope.** Memory, Dreaming and the shell security level belong to the core and have one scope for the install. Every Space and every teammate shares them; no Space has its own.
- **Safety is owned by the core.** One safety authority serves chat, delegated work and background work, and a Space cannot replace or narrow it. Refreshing a provider does not end the lifetime of caller tokens or Background processes. There is no install-wide kill switch; a run is cancelled and a process is stopped one at a time, and Main chat has no Stop control.
- **Building the core does not start background work.** Recovering state and making chat ready is separate from dispatching inbox work and scheduling Dreaming; only the serving entry point starts those.
- **A Space that needs a capability outside the core brings its own.** Unattended work, a channel outside the app, document search or any other such capability is a new decision.
- **Spaces are not built.** A Space is a module that connects to the core through one contract and that the core never imports. [the glossary](../glossary.md) keeps the term as planned.
- **The operator talks to Main by default.** Main starts a conversation, routes work and brings teammate results together. Opening a direct chat with any bot is planned, not built.
- **RushDino stays local.** The runtime, data and teams stay on the operator's machine.
- **Development data is disposable.** Until a release, tables that no feature uses may be dropped without a compatibility migration.

#### Open, for the operator to decide

- **Whether direct chats with any bot are built before Spaces.**

Why: the operator wants one product that is as quick to talk to as a thin chat client. A module that does not serve that chat makes it slower and harder to reason about. A small core is built and made fast first.

### Fast chat on one local runtime

- **Chat is how the operator works with the team.** The operator talks to Main and gets the answer in the same sitting. Delegation uses the same harness and trace store and gets no second runtime.
- **Speed is a requirement of chat, judged at the operator's screen:** time to the first visible sign of work, time to the final answer, and an app that stays responsive with a long history or a long run in progress. `scripts/benchmark.py` measures; it sets no pass/fail budget yet. A budget is recorded here once a measured baseline exists, not before.
- **Background work never slows chat.** An operator-present turn is not made to wait on delegated or maintenance work. Whether that needs an admission rule is decided by measuring contention first; none is added on assumption.
- **Reliability is part of speed.** A stalled stream, a hung backend or a truncated answer costs the operator more time than a slow one, so each is detected and recovered before the operator has to notice.
- **A provider stream that stops making progress fails the run.** Missing first content and stalled content are told apart, each with a deadline long enough for slow models; heartbeats and empty events do not count as progress. The failure releases the conversation and keeps delivered messages and completed effects. The operator may send a new turn; no request or tool is replayed automatically.

#### What the comparison could and could not show

The ideas below come from static inspection of the Reason and Grok Bot desktop builds in November 2026. Both run their agent loop remotely, so their loop, prompt, compaction and model routing were visible only as API descriptions, wire schemas, error names and flag names, never as running code. Items marked *described* rest on that weaker evidence and are tried behind a benchmark or eval before they are kept. Items marked *observed* were read in shipped local code.

#### Adopted, in order

Not built; [tech-debt.md](../tech-debt.md) lists each gap. A built item is decided in its owning section, not here.

1. **An agent's shell starts from a scrubbed environment,** so shell and git startup files cannot change what a command does; then the fence stops reads of secrets outside the workspace. *Observed*: a deny-by-default profile with network denied and startup files pointed at `/dev/null`. RushDino keeps its allow-by-default fence for ordinary work and narrows it; it does not switch ordinary shells to deny-by-default. Owner: [Shell commands write only inside a fence](features/safety.md#shell-commands-write-only-inside-a-fence).
2. **The operator secret moves to the OS keychain on macOS,** so reading a file is no longer enough to sign as the operator. *Observed*: a non-extractable device key held in the keychain. Owner: [Operator authentication is always on; agents reach only marked routes](features/safety.md#operator-authentication-is-always-on-agents-reach-only-marked-routes).
3. **The chat message list renders only what is near the viewport.** *Observed*: a hand-built windowed list. Owner: [What the workspace shows](features/web-app.md#what-the-workspace-shows).
4. **Failures carry a stable code that says whether retrying can help,** shared by the server, CLI and web, so a client retries or stops without reading prose. *Observed*: one error list used by every process. RushDino's refusal codes are the starting point; this extends them, it does not add a second scheme. Owner: [Logic lives in domain functions; tools, CLI and routes are adapters](features/tools-and-commands.md#logic-lives-in-domain-functions-tools-cli-and-routes-are-adapters).
5. **The static prompt layers use the longer Anthropic cache lifetime** if a benchmark shows fewer cache misses across idle gaps. *Described*. Owner: [A prompt is an Epoch snapshot that changes only at a boundary](features/context.md#a-prompt-is-an-epoch-snapshot-that-changes-only-at-a-boundary).

#### Open, for the operator to decide

- **Steering work that Main has delegated.** Main's own run can be steered. A Space has no conversation of its own, so whether and how the operator steers a Space teammate's work in progress is undecided.
- **Retry, rewind and fork for work in progress.**
- **Summarising ahead of the compaction threshold,** so compaction does not stall a turn. Worth a benchmark only if compaction shows up in measured turn latency.

#### Not adopted

- **A remote agent loop or hosted runtime,** and with it starting a machine early to hide its boot time. RushDino stays local; both products' central design choice is the one it rejects.
- **A client-side send journal for offline use.** The web client and the server share a machine or a tailnet; a send that fails is shown as failed.
- **Parsing shell commands to decide approval,** which would add a parser dependency, and **a per-action permission ladder** in place of the three security levels.
- **Switching providers when one fails.** A failed call is not retried on another provider, and a pinned or custom profile fails rather than switching accounts. The only fallback is the documented order among the operator's own official accounts when resolving the default.
- **Desktop-shell techniques** (code caches, staged bundles, helper apps, a bundled updater): they belong to an Electron client RushDino does not have.

Why: the operator wants RushDino to feel as quick as a thin chat client. Both compared products get there by moving the loop off the machine; RushDino keeps it local, so it earns the same feel in the local layer: less data moved per turn, faster detection of stalls, and delegated and maintenance work that stays out of chat's way. Ordering puts acknowledged debt first, because those gaps are already known to hurt and need no new decision. Evidence that was only described is tested before it is trusted.
