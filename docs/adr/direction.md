# Product direction

RushDino's core is chat with a team: a fast, local place to talk to Main and the bots the operator adds. Everything outside that core was removed, not moved. Spaces, the planned unit of extension, are not built. This file records that direction and which ideas from other agent products are adopted, left open or refused.

## The core is chat with a team; Spaces are planned (ADR 0102)

- **The core.** One Main bot the operator chats with, any bots the operator adds to the team, and what chat cannot run without: conversations, the agent runtime and delegation, model providers, safety and the shell fence, Background processes, tracing and metrics, Memory, Dreaming, skills, settings and the operator's apps. A new install starts with Main alone; there is no starter team and no default roles.
- **Removed, not moved.** These modules are deleted outright with their routes, tools, skills, screens, CLI commands and tables, and no Space inherits them: Experiments, Trials and Suites; Specs; the Project Library index; the knowledge graph and Knowledge search; Studios and Plugins; Telegram; Tasks, Task Preparation and Workflows; Environments, worktrees and repository tools; cron and Automations; Projects; and the Project-bound command-task system (`exec.*`, `execution.*`, `files.*`, `artifact.*`, code checks) with the Supervisor that ran it. Migrations `20261113053100` through `20261114120000_drop_projects.sql` drop their tables.
- **What replaced them.** The operator works with the team through chat and `delegate`. Agents edit files and run commands in their own workspace with `read`, `edit`, `write` and `bash`, and run servers as Background processes. Memory and Dreaming have one install-wide scope. Dreaming's schedule, idle compaction and the retention sweeps are internal timers.
- **A Space that needs a removed module brings its own.** Bringing back unattended work, a channel outside the app, document search or any other removed capability is a new decision, not a restoration.
- **Spaces are not built.** A Space would be a module that connects to the core: its own crate (`crates/build`, `crates/work`, `crates/film` are example names), its own team, routes, tools, skills, migrations and tables, and an interface built separately by the web and macOS apps. A contract crate (`crates/space`) would define what a Space contributes, starting with routes under `/api/spaces/<id>/`. Dependencies would run one way: a Space depends on the contract and the core, the core on no Space, and no Space on another. Only the binary would know the list of Spaces; the clients would ask the backend which exist and whether each is installed; installing would be switching on in configuration, live, with nothing contributed while off. None of this exists: no `crates/space`, no `/api/spaces`, no Space screens. [GLOSSARY.md](../../GLOSSARY.md) keeps the term as planned.
- **Safety is owned by the core.** Bootstrap loads one Safety instance and shares it with chat and the background owners; a provider refresh must not replace the lifetime of caller tokens and background processes. There is no install-wide kill switch; per-run cancellation and process stopping remain in the core (ADR 0033), but Main chat has no Stop button (ADR 0090).
- **Building the core does not start background workers.** The app builder recovers runs, approvals and process effects and makes chat ready without dispatching inbox work or scheduling Dreaming. `AppState::start_background_workers` activates them explicitly, once across state clones, and engine replacement preserves that activation even through a missing provider; the serving entry point calls it.
- **The operator talks to Main by default.** Main starts a conversation, routes work and brings teammate results together. Opening a direct chat with any bot is planned, not built (ADR 0010 says where each rule still holds).
- **RushDino stays local.** The runtime, data and teams stay on the operator's machine.
- **Development data is disposable.** Until a release, retired feature tables may be dropped without a compatibility migration.

### Open, for the operator to decide

- **Whether direct chats with any bot are built before Spaces.**
- **Whether the first Space needs its own Main** or one Main serves them all.

Why: the operator wants one product that is as quick to talk to as a thin chat client. Modules that did not serve that chat made it slower and harder to reason about, and moving them into a not-yet-built Space would only have kept them half-alive. Cutting them leaves a small core that is built and made fast first.

## Fast chat on one local runtime (ADR 0101)

- **Chat is how the operator works with the team.** The operator talks to Main and gets the answer in the same sitting (ADR 0010, 0090). Delegation uses the same harness and trace store and gets no second runtime.
- **Main speaks through `send_user`.** Acknowledgements, progress and the answer are messages Main sends with the tool; a turn ends when the model returns no tool calls without hitting its output limit, and there is no finish step. ADR 0090 holds the rule, including when plain text is shown as a fallback.
- **The first chat slice uses independent message bubbles.** The web shows each delivered message during a run and preserves it after completion and reload. User and bot messages both use bubbles; working status is separate, and completion adds no required closing bubble. 
- **Auto lets the harness choose the model.** Chat also offers explicit provider/model choices for the next turn; steering cannot change the active run's choice (ADR 0081).
- **Replies are Markdown.** Inline components are retired and removed (ADR 0038).
- **Speed is a requirement of chat, judged at the operator's screen:** time to the first visible sign of work, time to the final answer, and an app that stays responsive with a long history or a long run in progress. `scripts/benchmark.py` measures; it sets no pass/fail budget yet. A budget is recorded here once a measured baseline exists, not before.
- **Background work never slows chat.** An operator-present turn is not made to wait on delegated or maintenance work. Whether that needs an admission rule is decided by measuring contention first; none is added on assumption.
- **Reliability is part of speed.** A stalled stream, a hung backend or a truncated answer costs the operator more time than a slow one, so each is detected and recovered before the operator has to notice.

### What the comparison could and could not show

The ideas below come from static inspection of the Reason and Grok Bot desktop builds in November 2026. Both run their agent loop remotely, so their loop, prompt, compaction and model routing were visible only as API descriptions, wire schemas, error names and flag names, never as running code. Items marked *described* rest on that weaker evidence and are tried behind a benchmark or eval before they are kept. Items marked *observed* were read in shipped local code.

### Adopted, in order

The items below are still planned. A built item moves to "Already true, kept", updates its owning ADR section in place and leaves [tech-debt.md](../tech-debt.md).

3. **Steering in a Space's work conversation** follows Main's rule once those conversations exist. Main steering is built (ADR 0010); Spaces and their conversations are not.
5. **An agent's shell starts from a scrubbed environment,** so shell and git startup files cannot change what a command does; then the fence stops reads of secrets outside the workspace. *Observed*: a deny-by-default profile with network denied and startup files pointed at `/dev/null`. RushDino keeps its allow-by-default fence for ordinary work (ADR 0018) and narrows it; it does not switch ordinary shells to deny-by-default. Owner: ADR 0018.
6. **The operator secret moves to the OS keychain on macOS,** so reading a file is no longer enough to sign as the operator. *Observed*: a non-extractable device key held in the keychain. Owner: ADR 0063.
7. **The chat message list renders only what is near the viewport.** *Observed*: a hand-built windowed list. Owner: the web chat; MessageScroller anchoring is preserved.
8. **Failures carry a stable code that says whether retrying can help,** shared by the server, CLI and web, so a client retries or stops without reading prose. *Observed*: one error list used by every process. RushDino's refusal codes are the starting point; this extends them, it does not add a second scheme. Owner: ADR 0053.
9. **The static prompt layers use the longer Anthropic cache lifetime** if a benchmark shows fewer cache misses across idle gaps. *Described*. Owner: ADR 0005.

### Already true, kept

- **An output-limited answer continues in the same run, at most twice.** Earlier tool results and delivered bubbles remain intact; interrupted tool batches never execute, repeated earlier calls in the regenerated batch are refused, and exhaustion fails as incomplete (ADR 0045).
- **The managed launcher detects a hung backend.** Bounded `/healthz` probes, startup grace, consecutive failures, forced termination and a finite restart budget prevent an unresponsive child or restart storm from persisting unnoticed. Update safety retains ownership of replacement during installation (ADR 0077). Foreground/dev and native-bundle lifecycles are not turned into managed services.
- **Provider streams distinguish missing first content from stalled content.** `first_signal_timeout` includes headers and pre-response retries; `stream_stalled` starts after decoded text, reasoning or tool progress. Each permits 120 seconds without that progress, preserving the previous tolerance for slow models. Heartbeats and empty/metadata-only events do not renew the deadline; partial tool arguments do. Terminal events end the response without waiting for socket closure. A stall fails the run and releases its lane, preserving delivered bubbles and completed effects. The operator may try a new turn; no request or tool is automatically replayed. Anthropic's API-key JSON call retains its existing bounded total timeout; OAuth chat collects the streaming path (ADR 0081). The shared client-wide retryability vocabulary remains a separate planned item.
- **The web chat fetches only what changed.** A bounded initial snapshot and older pages replace full-history polling. An opaque cursor combines a durable sequence and live-input revision; reset, restart or retention expiry requires resync (ADR 0031).
- **SSE wakes the display reader.** A one-way authenticated stream replaces routine web and macOS transcript polling while connected. HTTP keeps all mutations; reconnect reads from the last applied delta cursor, never replays chat or tools. This replaces both the earlier WebSocket-push proposal and the legacy chat WebSocket; only dictation retains its separate audio WebSocket (ADR 0031).
- **A message sent during Main's run steers that same run** at the next safe tool-round boundary, without replaying completed effects or queuing a second turn. Stop is separate (ADR 0010).
- **An interrupted effect is unknown, never replayed** (ADR 0010, 0093, 0095). Both products journal intent before execution and refuse to re-run an uncertain request; RushDino already does.
- **Delegation is bounded** (depth 3, four top-level slots; ADR 0093). Reason bounds it the same way.
- **An agent's questions are typed cards answered in the conversation** (ADR 0016). Reason's input requests are the same idea.

### Open, for the operator to decide

- **Retry, rewind and fork for work in progress.**
- **Summarising ahead of the compaction threshold.** Grok Bot's flags describe preparing a summary near 70% so compaction does not stall a turn; RushDino compacts above 85% within the turn. Worth a benchmark only if compaction shows up in measured turn latency.

### Not adopted

- **A remote agent loop or hosted runtime,** and with it starting a machine early to hide its boot time. RushDino stays local; both products' central design choice is the one it rejects.
- **A client-side send journal for offline use.** The web client and the server share a machine or a tailnet; a send that fails is shown as failed.
- **Parsing shell commands to decide approval** (ADR 0059: no parser dependency), **a per-action permission ladder** (ADR 0016, 0017, 0066: three security levels), and **switching providers when one fails** (ADR 0081: a pinned profile fails rather than switching). Each stays as decided.
- **Desktop-shell techniques** (code caches, staged bundles, helper apps, a bundled updater): they belong to an Electron client RushDino does not have.

Why: the operator wants RushDino to feel as quick as a thin chat client while doing both kinds of work a team product does. Both compared products get there by moving the loop off the machine; RushDino keeps it local, so it earns the same feel in the local layer: less data moved per turn, faster detection of stalls, and unattended work that stays out of chat's way. Ordering puts acknowledged debt first, because those gaps are already known to hurt and need no new decision. Evidence that was only described is tested before it is trusted. The operator decided the two questions the comparison raised against earlier ADRs: Main speaks through `send_user`.
