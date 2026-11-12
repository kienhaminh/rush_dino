# RushDino Architecture

RushDino is a local AI workspace: Main (Dino) presents one outward identity while
shared teammates selected by role carry out the user's work on the user's own
machine. [GLOSSARY.md](GLOSSARY.md) defines the vocabulary; the
[decisions](docs/adr/) record why things are the way they are. The code is the
implementation reference, so this file keeps only the shape and the rules.

## Boundaries

SQLite owns durable run, policy, approval and delivery state; workspace files own
instructions and Documents. Derived indexes, Knowledge and trace projections never
replace those sources of truth. A terminal assistant run settles an unfinished request-root
status and timer when the trace/run identity is unambiguous; child evidence stays intact.
The common SQLite pool never reuses a connection with an abandoned transaction after cancellation.
Model-context inspection reads a bounded, redacted
request snapshot owned by its trace span, fetched only on demand; it does not
reconstruct historical model input from the current conversation or workspace.
Main and Telegram share default model resolution and agent runtime configuration.
Each channel owns its conversation context and delivery; group access rules remain
separate from model selection. A failed shared model resolution never selects a
stale Telegram-only fallback.
User-directed Telegram progress crosses the SystemBroker with its current run,
never a model-selected destination. Canonical outcome publication and notification
intents commit together; the gateway owns origin routing, authorization and durable
outbox delivery. Progress events project into channel history without entering the
model's assistant/tool-result sequence. Telegram binds each outgoing attempt to its transport.
Bot API persists uncertainty before HTTP and requeues only verified non-delivery (ADR 0091).
Optional outbound-only MTProto persists a stable random ID before sending, retries missing
acknowledgements with that ID, and recovers interrupted sends after restart (ADR 0092).
The Bot API gateway remains the sole inbound owner; changing transports never replays
a previously bound message through the other protocol.
The server schedules system-wide idle context maintenance; the agent runtime owns
eligibility, conversation serialization and atomic context persistence. Reusable context owners share a runtime-owned context lock with maintenance;
agent prompt bindings and single-use Workflow recovery stay with their execution owner.
Idle maintenance defaults to 45 minutes without a minimum context occupancy.
A successful compaction durably invalidates older occupancy measurements.
Pending prompt changes apply automatically to idle local user conversations and
after Dreaming, without an Apply now control. The runtime serializes refresh with
turns and transactionally defers active work and unfinished Task Plans; it preserves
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
candidates let Jev resolve confirmations while code checks concrete CLI deletion IDs;
matching a past action never supplies permission. Uncertain judgments enter the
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
Literal catalog Task/Run calls likewise preserve the authenticated Caller and execute through
their domain owners. Mutations retain the shell approval policy and kill switch. Their
private canonical requests are execution state, not skill instructions or compaction summaries;
pending projections are rebuilt for each model request (ADR 0099).

| Boundary | Owns |
| --- | --- |
| Web app (`web/`) | Primary operator surface; origin-scoped browser storage holds a session started by a one-time launch link. The web listener or dev gateway admits explicit session credentials as the operator; API signing and provider secrets stay server-side |
| macOS app (`macos/`) | Optional native client; launches its own server and shares Telegram setup with the web app |
| Server | HTTP/WebSocket adapters, provider resolution, Workflow dispatch, Telegram gateway, runnable environments |
| Agent runtime | Turns, conversation completion, queues, cron, Epochs, kill switch, tools, Library, Specs, Trials, Dreaming |
| Providers | LLM transports, model catalog/tiers and subscription quotas |
| Auth | Provider subscription sign-in (OAuth) and token refresh |
| Knowledge graph | Facts extracted from sources, with their evidence |
| Security | Authentication, policy, path confinement and task grants |
| Supervisor | Confined process execution, journaling and recovery |
| Common | Shared contracts, configuration, migrations, Jev and bundled assets |
| CLI | Headless bootstrap, service control and recovery; managed macOS/Linux service updates own backend child replacement, while the kill switch works with the server down |

Environment data stays worktree-owned: no data or a SQLite snapshot. The server
does not administer external PostgreSQL databases (ADR 0039).

Web screens compose the shadcn design-system components in `web/src/components/ui/`.
Those components own appearance and variants; screens own layout. The web lint
gate enforces this boundary and semantic theme colors (ADR 0031).
Agent identity uses client-rendered initials; generated teammate drawings and their
server endpoint are retired. The branded Dino mascot remains separate (ADR 0097).

Windows shares the Rust runtime and web workspace, with native filesystem and
Task Scheduler adapters. Confined process execution remains unavailable on Windows;
WSL2 is an optional Linux runtime path (ADR 0078).

The Workflow page manages saved, fixed definitions used by Tasks. A Task owns its execution
history and retains its admitted Workflow policy. Reusable definitions and execution
graphs have distinct lifecycles and records; ad-hoc adaptive execution uses a
Task-local policy.

```text
web app / macOS app / Telegram / rushdino CLI
                |
       Local HTTP + WebSocket server
                |
       Runtime + Workflow dispatcher ---> Providers
          |        |        |
          |        |        +--> Supervisor --> confined execution
          |        +--> Main / shared role teammates
          +--> Tools / Library / Memory / Knowledge / MCP
                |
       SQLite + RUSHDINO_HOME files
```

## Decisions

The current decisions live in [docs/adr/](docs/adr/), one file per area. Each section
keeps its original ADR number, so code that cites "ADR 00xx" still resolves.

| File | Covers |
| --- | --- |
| [team.md](docs/adr/team.md) | Main and shared teammates, the Main conversation, background sessions, when agents ask |
| [workflows.md](docs/adr/workflows.md) | Tasks and phases, fixed and adaptive script Workflows, runnable environments |
| [runtime-and-safety.md](docs/adr/runtime-and-safety.md) | Command interface, domain functions and adapters, tracing, shell risk rating, the shell fence (Seatbelt, Landlock), Agent runs, the file tools' edit and stale-write contract, code verification checks, repository context, background processes, caller tokens, operator authentication, agent and Main routes, no budgets |
| [context-and-knowledge.md](docs/adr/context-and-knowledge.md) | Epoch prompts, Project context, Specs, Library search, skills |
| [memory-and-improvement.md](docs/adr/memory-and-improvement.md) | Memory, Dreaming and Guidance, risk tiers, Trials that compare models |
| [models.md](docs/adr/models.md) | Which model and effort each run uses |
| [surfaces.md](docs/adr/surfaces.md) | Headless web workspace, inline UI, OpenUI panels, Studios |

## Architectural rules

Production startup fixes endpoint admission quotas. Relaxed integration quotas
require a Cargo-gated AppState builder called by a separate test executable;
production entry points cannot select them (ADR 0094).

- **Coherence over fragmentation.** Route team results through Main so the
  operator receives one coherent voice.
- **Runtime first.** Make important behavior visible in durable runtime state and
  events; interrupted effects stay unknown until reconciled, never replayed blindly.
- **Memory is product state.** Identity and shared memory have explicit ownership
  and refresh rules.
- **Safety is structural.** Policy and execution scope live in admission and
  execution contracts, not in prompts. The operator's run security level travels
  with delegated work; Full Access explicitly removes shell confinement (ADR 0066).
  Development scripts also separate verification from destructive or external effects;
  their explicit-scope guards are not an authorization system (ADR 0100).
- **Lean core.** Core owns continuity, orchestration, safety and operability.
  Optional capability goes to teammates, skills, workspace assets or extensions.
- **Logic lives in domain functions.** Tools, CLI commands, HTTP routes and the
  Telegram gateway are adapters: they parse input, resolve the caller, call one
  domain function and format its result. Adapters hold no rules and never call
  another adapter (ADR 0053).
  Command tasks parse literal catalog CLI calls without starting a host shell;
  the catalog enforces their existing grants, scope, limits and receipts (ADR 0045).
  Product Task/Run commands share that catalog, not command-task authority or cached
  observations. Task owns versioned mutations and deletion receipts; Run owns admission
  deduplication and fresh observation. Command completion and Run outcome remain separate.

## Direction

The web app and local server come first; the macOS app follows once the web is
stable. Keep runtime, UI, memory and tool changes aligned with persistent teams,
one outward identity and a local operator surface. Library Parts and Plugins
remain planned; see the [glossary](GLOSSARY.md).
