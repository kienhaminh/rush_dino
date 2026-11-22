---
title: "Glossary"
---

Canonical vocabulary for the RushDino product: the agents it runs and what they work with. Words about working on the repository (lead, worker, brief, repo skill) are in [Working on the repository](engineering/index.md). `(planned)` distinguishes
design intent from shipped behavior; [the architecture](architecture.md) describes
ownership and lifecycle contracts.

## Language

### Organisation

**Space** (planned):
The place for one kind of work, a backend module (its own crate) that would connect to the core through one contract and bring its own team, tools, skills and screens. The only planned unit of extension; none is built and the core imports none. All Spaces share one Main and one database, and are switched on in configuration. An agent's working folder is a "workspace" in code, a different thing.
_Avoid_: Workspace (an agent's working folder in code), mode, profile, plugin

**Shared record** (planned):
Data a Space publishes through the Space contract for other Spaces to read by kind. The only way one Space uses another's data.
_Avoid_: Export, shared table

**Song** (planned):
In the `music` Space, one voice: a key, a meter, a tempo, a line of notes with lyrics attached note by note. Stored as MusicXML, one append-only version per save.

**Fit flag** (planned):
A mark the `music` checker puts on a syllable whose tone or stress fights its note. It does not block a save; the operator decides.

**Team**:
The Agents the operator works with: Main and the bots the operator creates. A new install has Main alone.
_Avoid_: Herd, crew

**Main**:
The global chat for deliberate user messages; selects teammates by role or does the work itself, and synthesizes their results into one answer. UI actions use Background sessions.
_Avoid_: Director, CEO, orchestrator

**Background session**:
A separate conversation for a UI action, preserving Main's draft, selection, transcript and queue. Receives its result once and takes no follow-up. It uses the Operator prompt with an action-specific tool scope and never runs as Main: its Caller token only reads.
_Avoid_: Hidden chat, side chat

**Agent**:
A definition (prompt, model tier, tools, claim tags) for the whole install, reused through isolated sessions.
_Avoid_: Employee, worker

**Write scope**:
An area a delegated teammate may change: its workspace, or the temporary directories shared by agent shells in one runtime home. Teammates do not write the same workspace concurrently; shells with access to shared temp take turns.

**Model tier**:
A capability level (`fast`, `balanced`, `deep`) Main selects for delegated team work, defaulting to `fast`.
_Avoid_: Model level, model size

**Model selection**:
The chat choice between Auto, which lets Main choose, and an explicit provider/model for the next turn. Auto uses the harness default unless the operator enables Model/effort routing. Main still selects a Model tier for delegated work.
_Avoid_: Model routing mode

**Model/effort routing**:
An opt-in choice of a model and reasoning effort together for one Main Auto run, from the operator's approved roster on the same connection. Uncertain decisions retain the run's baseline pair; explicit model choices bypass routing.

**Security level**:
The operator's choice of shell authorization, one for the install: Standard asks when needed, Auto Review uses independent risk-tiered review to approve routine bounded work and asks the operator when potentially unsafe or unclear, and Full Access removes shell approval and confinement.

**Reviewer**:
Independent Jev judgments of a proposed shell action's risk, operator authorization, target correspondence and effect clarity using the captured execution scope. Code combines typed answers into automatic allow, operator approval needed, or a clear denial; evidence, signals and the result are durable. It uses the TypeSafe connection, with no generative LLM fallback. A review failure is distinct from a denial.

**Background provider**:
The connected provider used for background work (inbox and Background sessions).
_Avoid_: Background model

**Temperament**:
An Agent's permanent personality: one primary and at most one secondary trait, stored at creation and expressed as manner without reducing quality. Changing it requires replacing the Agent.
_Avoid_: Persona, mood

**Avatar**:
An Agent's uppercase display-name initial, falling back to its ID. The branded Dino mascot is separate.
_Avoid_: Icon, profile picture

### Sessions

**Agent session**:
An isolated conversation and tool execution context using an Agent definition. Each session keeps its own execution scope, trace and result.

**Steering request**:
A message the operator adds to Main's current turn to redirect its ongoing work, rather than starting another turn. It is not a Stop request or an answer to an approval or question card.
_Avoid_: Queued turn, interrupt-and-restart

**Managed command**:
A RushDino management operation whose execution owner retains its intent and unresolved outcome independently of the agent's conversation summary. Admission of work is not completion of that work.

**Background process**:
A long-running shell command (a dev server, a watcher, a long test run) the server keeps after the `bash` call that started it, with `rushdino process start`: run like that agent's `bash` command, with bounded output to read and wait on, stopped on request, at the end of its lifetime, on a conversation reset or server stop.

**Detached shell owner**:
A separate runtime worker that preserves an agent shell and its pending CLI calls while the server is replaced. Its durable result reconnects the suspended tool call; cancellation and active execution time limits still apply.

**Caller token**:
The secret the server gives one agent `bash` command or Background process in `RUSHDINO_CALLER_TOKEN`, bound to that agent's run context; a `rushdino` call presenting it runs as that agent on the agent routes only (Main's also on the Main routes), and it stops working when the execution ends, its conversation is reset or its ordinary server-owned execution is lost on restart. A tracked detached shell can reconnect after server replacement using its persisted digest and original Caller; its raw token remains only in the worker environment.
_Avoid_: caller header

**Agent route**:
An API route marked `Agent` in the route table, which any Caller token may call; every other route is the operator's, or a Main route, and refuses other tokens with `operator_only`.

**Main route**:
An API route marked `Main` in the route table: management of RushDino (agents, skills, sessions, run abort, config) that only Main's own Caller token may call besides the operator. Main is actor `main` at delegation depth 0 in a turn started as Main's in an operator chat; a teammate, delegate, inbox turn or Background session gets `operator_only`.

**Launch token**:
A one-time secret, valid for two minutes, that `rushdino open` gets from the signed API and puts in the web app link (`?launch=`); opening the link spends it and starts a Browser session.
_Avoid_: login link, magic link

**Browser session**:
The signed, expiring credential the web listener (or the loopback dev gateway) issues when a Launch token is spent. The browser keeps it in origin-scoped storage and explicitly attaches it to API requests or the dictation WebSocket; cookies grant no authority. Never a Caller token, never accepted on the API listener.

**Run**:
One tracked/traced execution: an agent request or delegation. This is the meaning used by runtime runs, and `/api/runs`.

### Documents and Memory

**Memory**:
The retained connections between past conversations, feedback and their context that help the agent respond to the present request; it includes source evidence and derived records. One install-wide store, shared by Main and every teammate: no member keeps a private Memory.

**Memory evidence**:
An original message or feedback item that supports a remembered claim and lets the operator trace it back to its source.

**Short-term memory**:
New, recently used or frequently used Memory kept readily available for ongoing work.

**Long-term memory**:
Less frequently used Memory retained with its context and evidence and available for recall; this classification does not imply greater authority or importance.

**Memory context**:
The user and agent environment in which information applies, including its interaction and feedback relationships; changes to that context remain part of its history.

**Recall hint**:
A short, ephemeral pointer placed just before the user's message when Memory clearly relates to it: at most one Memory item, cut short, with the command to read further. Memory is never imported up front.

**Dreaming**:
Scheduled overnight or idle background pass, with no manual trigger; the web and macOS Learning screens only display its logs and proposals. The only writer of derived Memory and Guidance items: it distills Observations, organizes Memory and its short-term or long-term classification, preserves evidence and history, and measures, retires or reverts its own changes. It applies routine Memory changes itself, with authenticated undo, and asks approval for what reaches everyone; one dream runs at a time over the install-wide scope.

**Pinned instruction**:
An explicit user instruction or correction that reaches briefs and Main's context verbatim without waiting for Dreaming, install-wide; a newer one on the same claim key supersedes it. Only the user edits or removes it; Dreaming never rephrases, merges or retires it.

**Observation**:
An immutable record a dream extracts from a turn in the day's messages or work that carries feedback (a user correction or instruction, a rejected approval or a failed tool), linked to that turn and its speaker's provenance; foreground work writes none.

**Guidance item**:
One learned instruction in the form "when ‹condition›, ‹action›" with a target, evidence and Issue, admitted once it passes a comprehension test (the runtime prompt applies it to a held-out episode and not to a near-miss; it is dropped after two failed rephrases). Targets are `main`, `team`, `agent:*`, `skill:*` and `tool:*`; only `main` Guidance is delivered, and every item waits for operator approval in the dream journal. Applied items reach prompts from the next Epoch. Dreams measure items, revert harmful ones, retire weak ones and keep each scope within its Guidance budget.
_Avoid_: Lesson

### Quality and improvement

**Span**:
A timed trace-tree step, from Main to one LLM or tool call.

**Purpose**:
Why an LLM call occurred (`chat`, `tool_loop`, `compaction`, `dreaming`, ...), recorded on its Span and retained with its Epoch in daily rollups.

**Issue**:
The recurring failure a Guidance item addresses, named by one key so a dream proposes at most one item for it.
_Avoid_: Bug, incident

**Improvement**:
A proposed/applied skill, prompt, Memory, Guidance or preference change with evidence and revert.

**Context compaction**:
Summarizing older model context while retaining the full stored chat transcript and the latest exchange. Compaction invalidates earlier context-window measurements while keeping the owner's prompt contract: interactive chats refresh their Epoch, and agent-owned or frozen bindings stay intact during idle maintenance. Idle sessions throughout the system use Settings → General's enabled state, inactivity period and context threshold (default: enabled, 45 minutes, no minimum context occupancy); active or waiting work postpones it.

**Epoch**:
A conversation's snapshot of instructions, and skill/agent indexes. It is created when the conversation starts and refreshed at compaction, context reset or automatic idle/Dreaming maintenance for user conversations. Active work defers automatic refresh; agent-owned and frozen bindings stay with their execution owner, and a running turn keeps its snapshot. Memory retrieval reads current data independently.

**Developer mode**:
A per-browser web app setting, off by default, that shows the diagnostic tools: message traces, the context breakdown and sent request, the Activity Monitor, detailed Metrics tabs, the log level and the runtime home. It changes only what is shown, never what is recorded. See [Web app](features/web-app.md#developer-mode-shows-the-diagnostic-tools).
_Avoid_: Debug mode, advanced mode

### Operations and delivery

**Update maintenance**:
A short admission lease used by the managed service to check that work is idle
before replacing its backend. Existing work is not cancelled; the lease expires
if the update owner disappears.

**User notification**:
A durable intent to show a progress update (`send_user`) or a canonical outcome in its originating conversation; it never merges model history.
