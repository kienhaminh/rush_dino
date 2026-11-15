# RushDino Architecture

RushDino is a local place to chat with a team of bots: the operator talks
to Main (Dino), and the team carries out the work on the operator's own machine.
Everything outside chat with a team was removed, not moved. Planned (ADR 0102):
the operator can talk to a teammate directly, and Spaces extend the core with
modules of their own; neither is built. [GLOSSARY.md](GLOSSARY.md) defines the vocabulary; the
[decisions](docs/adr/) record why things are the way they are. The code is the
implementation reference, so this file keeps only the shape and the rules.

## Boundaries

Anthropic owns its native response blocks; the agent preserves them through tool rounds,
checkpoints and transcript storage, while display feeds omit the opaque payload. OAuth
credential refresh shares the cross-process configuration lock with configuration writers.
Auth owns an in-flight rotation through persistence independently of caller cancellation;
runtime snapshot loading releases that lock before resolving authenticated providers (ADR 0081).

SQLite owns durable run, policy and approval state; workspace files own
instructions. Derived indexes and trace projections never
replace those sources of truth. A terminal assistant run settles an unfinished request-root
status and timer when the trace/run identity is unambiguous; child evidence stays intact.
The common SQLite pool never reuses a connection with an abandoned transaction after cancellation.
Model-context inspection reads a bounded, redacted
request snapshot owned by its trace span, fetched only on demand; it does not
reconstruct historical model input from the current conversation or workspace.
Main resolves its default model and agent runtime configuration through one fallible
resolver; a failed resolution never selects a stale fallback.
Chat's Auto choice uses that resolver by default. Opt-in model/effort routing freezes its baseline and roster at admission, selects at lane activation, and durably records the applied pair before inference (ADR 0103). Admission excludes Terra/Luna candidates below medium without rewriting the baseline or manual choices. Automatic switching preserves the current context and Epoch; explicit browser choices bypass routing. Steering and approval recovery retain the Run's applied pair.
Routing Choice matches the operator's suitability descriptions; an independent Noul gates scope clarity. Neither judgment measures downstream model capability.
User-directed progress (`send_user`) is a durable notification intent tied to its current
run, never a model-selected destination. Canonical outcome publication and notification
intents commit together. Progress events project into the web transcript without entering the
model's assistant/tool-result sequence.
The conversation domain also owns the web's display transcript: sent messages retain
their identity across completion, separately from model context. A run ends on a
model response with neither tool calls nor an output-limit stop. The harness owns
bounded output-limit continuation in that same run; it never dispatches interrupted
tool batches or replays earlier calls to recover (ADR 0045). The tool-round budget permits a response to the
last allowed round, but no further tool execution; an over-budget tool request or
persistent repetition fails without a forced summary. Run status is not a required
closing message (ADR 0090, 0101).
The runtime owns operator Steering requests for the active Main run, distinct from
the queue of new turns. Durable admission and completion share a serialization
boundary so the model cannot finish with accepted steering unread. Steering
preserves completed effects and frozen authority; cancellation closes in-flight
model requests and suppresses late completion output without removing messages
already delivered (ADR 0010, 0033).
Safety belongs to the core runtime. Bootstrap loads it once and preserves the
lifetimes of caller tokens and background processes across provider refreshes. Core app construction
recovers interrupted effects and prepares chat without starting inbox dispatch or
Dreaming; `AppState::start_background_workers` starts them once across state clones,
and provider replacement preserves that activation, including when a provider becomes
unavailable and reconnects.
Dreaming starts only from the overnight/idle scheduler; its web surface reads logs
and proposals without starting runs or making review decisions. Approval and undo
remain explicit authenticated domain operations, not automatic side effects.
The server schedules system-wide idle context maintenance; the agent runtime owns
eligibility, conversation serialization and atomic context persistence. Reusable context owners share a runtime-owned context lock with maintenance;
agent prompt bindings stay with their execution owner.
Idle maintenance defaults to 45 minutes without a minimum context occupancy.
A successful compaction durably invalidates older occupancy measurements.
Pending prompt changes apply automatically to idle local user conversations and
after Dreaming, without an Apply now control. The runtime serializes refresh with
turns and transactionally defers active work; it preserves
transcripts, historical Epochs, and agent-owned or frozen bindings. The authenticated
explicit refresh endpoint remains for tooling, with owned-conversation admission.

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
pending projections are rebuilt for each model request (ADR 0099).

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

Web screens compose the shadcn design-system components in `web/src/components/ui/`.
Those components own appearance and variants; screens own layout. The web lint
gate enforces this boundary and semantic theme colors (ADR 0031).
The agent's display reader owns transaction-consistent transcript projection and
durable invalidations. The server combines it with live-input revisions and
signed cursors; web and macOS merge delta identities and pages without replacing the
live cursor. An authenticated, conversation-scoped SSE stream wakes that reader;
it carries no transcript or applied cursor and never admits work. HTTP still
owns mutations, and delta polling covers a disconnected stream. This feed is a
display synchronization boundary, not a second event runtime or an execution
replay log. There is no chat WebSocket; the separate dictation WebSocket carries
bidirectional audio only (ADR 0031).
Agent identity uses client-rendered initials; generated teammate drawings and their
server endpoint are retired. The branded Dino mascot remains separate (ADR 0097).

Windows shares the Rust runtime and web app, with native filesystem and
Scheduled Task service adapters. The shell fence remains unavailable on Windows;
WSL2 is an optional Linux runtime path (ADR 0078).

```text
web app / macOS app / rushdino CLI
                |
       Local HTTP + SSE server (dictation: WebSocket)
                |
       Runtime ---> Providers
          |        |        |
          |        +--> Main and its team
          +--> Tools / Memory / MCP
                |
       SQLite + RUSHDINO_HOME files
```

## Decisions

The current decisions live in [docs/adr/](docs/adr/), one file per area. Each section
keeps its original ADR number, so code that cites "ADR 00xx" still resolves.

| File | Covers |
| --- | --- |
| [team.md](docs/adr/team.md) | Main and teammates, conversations, background sessions, when agents ask |
| [workflows.md](docs/adr/workflows.md) | Retired orchestration decisions (ADR numbers reserved) |
| [runtime-and-safety.md](docs/adr/runtime-and-safety.md) | Command interface, domain functions and adapters, tracing, shell risk rating, the shell fence (Seatbelt, Landlock), the file tools' edit and stale-write contract, background processes, caller tokens, operator authentication, agent and Main routes, no budgets |
| [context-and-knowledge.md](docs/adr/context-and-knowledge.md) | Epoch prompts, Memory recall, skills |
| [memory-and-improvement.md](docs/adr/memory-and-improvement.md) | Memory, Dreaming and Guidance, risk tiers |
| [models.md](docs/adr/models.md) | Which model and effort each run uses |
| [surfaces.md](docs/adr/surfaces.md) | The web app |
| [direction.md](docs/adr/direction.md) | The chat-only core and planned Spaces, fast chat on one local runtime; what is adopted from other agent products |

## Architectural rules

Production startup fixes endpoint admission quotas. Relaxed integration quotas
require a Cargo-gated AppState builder called by a separate test executable;
production entry points cannot select them (ADR 0094).

- **Each conversation has one voice.** Work that goes through Main comes back as
  Main's answer.
- **Runtime first.** Make important behavior visible in durable runtime state and
  events; interrupted effects stay unknown until reconciled, never replayed blindly.
- **Memory is product state.** Identity and Memory have explicit ownership
  and refresh rules.
- **Safety is structural.** Policy and execution scope live in admission and
  execution contracts, not in prompts. The operator's run security level travels
  with delegated work; Full Access explicitly removes shell confinement (ADR 0066).
  Development scripts also separate verification from destructive or external effects;
  their explicit-scope guards are not an authorization system (ADR 0100).
- **Lean core.** The core owns chat with a team: continuity, safety and
  operability. Modules outside it are removed, not moved, and not kept behind a
  flag (ADR 0102). A capability that needs one is a Space or a skill; a Space
  is a planned module that connects through one contract and that the core
  never imports. None is built.
- **Logic lives in domain functions.** Tools, CLI commands and HTTP routes
  are adapters: they parse input, resolve the caller, call one
  domain function and format its result. Adapters hold no rules and never call
  another adapter (ADR 0053).
  The command catalog keeps only `catalog`, `system`, `machine` and `run` commands (ADR 0045).
  Run owns admission deduplication and fresh observation. Command completion and Run outcome remain separate.

## Direction

The web app and local server come first; the macOS app follows once the web is
stable. The core is chat with a team and nothing else; Spaces, if built, extend
it without the core importing them (ADR 0102). Chat must feel immediate, and
background work must not slow it (ADR 0101).
