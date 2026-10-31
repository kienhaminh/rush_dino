# RushDino Architecture

RushDino is a local AI workspace: Main (Dino) presents one outward identity while
shared teammates selected by role carry out the user's work on the user's own
machine. [GLOSSARY.md](GLOSSARY.md) defines the vocabulary; the
[ADRs](docs/adr/) record why things are the way they are. The code is the
implementation reference, so this file keeps only the shape and the rules.

## Boundaries

SQLite owns durable run, policy, approval and delivery state; workspace files own
instructions and Documents. Derived indexes, Knowledge and trace projections never
replace those sources of truth.

| Boundary | Owns |
| --- | --- |
| Web app (`web/`) | Primary operator surface; the server's web listener or the loopback dev gateway admits same-origin requests as the operator without exposing credentials to browser code |
| macOS app (`macos/`) | Optional native client; launches its own server, manages Telegram and dictation |
| Server | HTTP/WebSocket adapters, provider resolution, Workflow dispatch, Telegram gateway, runnable environments |
| Agent runtime | Turns, conversation completion, queues, cron, Epochs, kill switch, tools, Library, Specs, Trials, Dreaming |
| Providers | LLM transports, model catalog/tiers and subscription quotas |
| Security | Authentication, policy, path confinement and task grants |
| Supervisor | Confined process execution, journaling and recovery |
| Common | Shared contracts, configuration, migrations, Jev and bundled assets |
| CLI | Headless bootstrap, service control and recovery; the kill switch works with the server down |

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

## Key decisions

| Area | Decision | ADR |
| --- | --- | --- |
| Team | Main selects shared teammates by role per request; no permanent Project PM | [0026](docs/adr/0026-main-selects-teammates-by-role.md) |
| Conversations | One writable Main conversation; UI actions run in background sessions | [0010](docs/adr/0010-persistent-project-pm-and-single-main-chat.md), [0013](docs/adr/0013-ui-actions-run-in-background-sessions.md) |
| Tasks | Tasks own request, criteria and phase history; each phase runs one Workflow | [0028](docs/adr/0028-task-process-phases.md) |
| Workflows | Script nodes with mandatory validators; fixed or adaptive graphs | [0029](docs/adr/0029-script-workflow-runtime.md), [0036](docs/adr/0036-retire-graph-schema-v2-v3.md) |
| Environments | A Task phase can run its candidate in an isolated worktree with services | [0039](docs/adr/0039-runnable-environments-per-task-phase.md) |
| Commands | CLI, HTTP and agent `command` share one documented catalog | [0006](docs/adr/0006-headless-runtime-and-agent-command-interface.md) |
| Prompts | Cache-stable prompts refreshed only at Epoch boundaries | [0005](docs/adr/0005-cache-stable-prompts-and-epoch-updates.md), [0023](docs/adr/0023-project-context-snapshots-replace-document-pins.md) |
| Specs and Library | Living Specs with DB-owned approval; per-Project FTS5 search | [0008](docs/adr/0008-living-specs-with-approved-revisions.md), [0009](docs/adr/0009-project-library-search-with-fts5.md) |
| Memory | Dreaming is the single writer of derived Memory and Guidance | [0022](docs/adr/0022-memory-retains-evidence-in-one-graph.md), [0035](docs/adr/0035-dreaming-is-the-single-memory-writer.md) |
| Self-improvement | Risk-tiered changes; side-by-side Trials before promotion | [0004](docs/adr/0004-risk-tiered-self-improvement.md), [0007](docs/adr/0007-operator-side-by-side-trials.md) |
| Asking | Agents decide when to ask; Jev rates shell commands | [0016](docs/adr/0016-agents-decide-when-to-ask.md), [0017](docs/adr/0017-jev-rates-shell-commands.md) |
| Confinement | Shell and coding agents run in a Seatbelt fence | [0018](docs/adr/0018-shell-commands-run-in-a-seatbelt-fence.md), [0037](docs/adr/0037-opencode-runs-as-a-coding-agent-over-acp.md) |
| Models | Runs default to the Main chat model; Jev may pick per message | [0019](docs/adr/0019-jev-picks-the-model-per-message.md), [0021](docs/adr/0021-background-runs-derive-their-model.md), [0032](docs/adr/0032-runs-default-to-the-main-chat-model.md) |
| Spend | Cost is metered and traced, never capped | [0033](docs/adr/0033-remove-resource-budgets.md) |
| Tracing | Local span store | [0003](docs/adr/0003-local-span-store-for-tracing.md) |
| Skills | Run-scoped skill snapshots and live discovery | [0027](docs/adr/0027-run-scoped-skills-and-live-discovery.md) |
| UI in replies | Inline components compiled from replies; shared OpenUI panels for live entities | [0038](docs/adr/0038-inline-intelligent-ui.md), [0034](docs/adr/0034-shared-openui-panels.md) |
| Headless web | The server hosts the browser workspace on loopback or the tailnet | [0031](docs/adr/0031-server-hosts-the-browser-workspace.md) |
| Studios | Sandboxed apps that agents build and operators permit | [0035](docs/adr/0035-studios-are-sandboxed-agent-built-apps.md) |

## Architectural rules

- **Coherence over fragmentation.** Route team results through Main so the
  operator receives one coherent voice.
- **Runtime first.** Make important behavior visible in durable runtime state and
  events; interrupted effects stay unknown until reconciled, never replayed blindly.
- **Memory is product state.** Identity and shared memory have explicit ownership
  and refresh rules.
- **Safety is structural.** Policy and execution scope live in admission and
  execution contracts, not in prompts.
- **Lean core.** Core owns continuity, orchestration, safety and operability.
  Optional capability goes to teammates, skills, workspace assets or extensions.

## Direction

The web app and local server come first; the macOS app follows once the web is
stable. Keep runtime, UI, memory and tool changes aligned with persistent teams,
one outward identity and a local operator surface. Library Parts and Plugins
remain planned; see the [glossary](GLOSSARY.md).
