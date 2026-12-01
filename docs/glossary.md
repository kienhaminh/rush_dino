---
title: "Glossary"
---

Canonical vocabulary for the RushDino product: the agents it runs and what they work with. Words about working on the repository (coding agent, repo skill) are in [Working on the repository](engineering/index.md). `(planned)` distinguishes
design intent from shipped behavior; [the architecture](architecture.md) describes
ownership and lifecycle contracts.

## Language

### Organisation

**Space**:
A module for one kind of work that connects to the core through one contract; see [Spaces](features/spaces.md). An agent's working folder is a "workspace" in code, a different thing.
_Avoid_: Workspace (an agent's working folder in code), mode, profile, plugin

**Channel**:
One chat outside RushDino that a bot sits in, such as a Telegram group, topic or a DM with someone other than the operator; `pending`, `active`, `paused` or `blocked`. See [Channels](features/channels.md).
_Avoid_: Room, conversation (a RushDino transcript)

**Channel account**:
A bot's own identity on one outside platform, such as its Telegram BotFather token. Belongs to exactly one bot.
_Avoid_: Integration, connector

**Seat**:
A bot's place in a channel: `lead` (answers by default), `member` (answers when addressed) or `observer` (reads only).

**Channel card**:
The server-built description of where a channel turn is happening (platform, channel, seat, sender and role, limits, operator notes), added to every channel turn.

**Participant**:
A person on an outside platform, with an operator-set role: `operator`, `staff`, `customer` or `blocked`.
_Avoid_: User (the operator), member (a seat role)

**Shared record** (planned):
Data a Space publishes through the Space contract for other Spaces to read by kind. The only way one Space uses another's data.
_Avoid_: Export, shared table

**Design file**:
In the `design` Space, a folder the operator registers; its subfolders are pages and its `.svg` and `.html` files are frames. See [Design](features/space-design.md).
_Avoid_: Document, project (a Build project)

**Frame**:
In the `design` Space, one self-contained SVG or HTML file drawn on the canvas, never run as code in the app.
_Avoid_: Artboard, screen

**Workspace tab**:
In the `build` Space, one view in the session panel beside a session's feed: Overview, Changes, Files or Processes (always there, in that order), or an Office page opened from the feed. Kept per browser; closing a page tab stops nothing. See [Workspace tabs](features/spaces.md#workspace-tabs).
_Avoid_: Pane

**Song** (planned):
In the `music` Space, one sung voice (a key, a meter, a tempo, a line of notes with lyrics attached note by note) and an optional arrangement. Stored as MusicXML, one append-only version per save.

**Fit flag** (planned):
A mark the `music` checker puts on a syllable whose tone or stress fights its note, or on a melody note or chord that fights the harmony. It does not block a save; the operator decides.

**Arrangement** (planned):
In the `music` Space, what plays under the sung voice: chords, a style, the accompaniment, bass and drum parts code generates from them, and a mix per track. The operator can edit it on the song screen; the melody and lyrics change only through chat. See [Arrangement](features/music.md#arrangement).

**Thread**:
In a Build Session, a strand of the work that Dino names when it splits a request, holding the session tasks labelled with it; its progress is read from those tasks. See [Threads and progress](features/spaces.md#threads-and-progress).
_Avoid_: Workstream, epic; the session's chat feed or the session itself

**Page**:
In the `office` Space, one document: a title, properties and blocks, in the Team or Private section of the page tree, optionally under a parent page, written by the operator or by a bot; see [Office](features/office.md).
_Avoid_: Doc, note, file

**Team**:
The peer Bots in the workspace: Dino (`main`) as the Primary Bot and any bots created by the operator or other bots. A new install starts with Dino alone.
_Avoid_: Herd, crew, subordinate

**Main**:
The Primary Bot (`Dino`) for deliberate user messages; selects specialist bots or does the work itself, and synthesizes their results into one answer. UI actions use Background sessions.
_Avoid_: Director, CEO, orchestrator

**Background session**:
A separate, read-only conversation for a UI action. It uses the Operator prompt with an action-specific tool scope. See [Background sessions](features/team.md#background-sessions).
_Avoid_: Hidden chat, side chat

**Agent**:
A persistent Bot definition stored in SQLite `bots` (display name, prompt, self-managed `rules` and seat notes, model/effort, tools, skills, claim tags), reused through isolated sessions.
_Avoid_: Employee, worker, subordinate teammate

**Bot self-management**:
A bot's own working `rules` and versioned seat notes (`bot_seat_notes`), maintained autonomously by the bot via `memory` (`read_self`, `update_self_notes`, `update_self_rules`) inside the host safety boundary.

**Write scope**:
An area a teammate may change: its workspace, or the temporary directories shared by agent shells in one runtime home. See [Team messaging](features/team.md#peer-messaging).

**Mission**:
One linked chain of inter-agent messages (`mission_id`) started from a turn, carrying the originating chat, verified operator task provenance, and a bounded hop count (`max_mission_hops`).

**Model tier**:
A capability level (`fast`, `balanced`, `deep`) set in a bot's or loop's settings. See [Teammate model tiers](features/models.md#teammate-model-tiers).
_Avoid_: Model level, model size

**Model selection**:
The chat choice between Auto and an explicit provider and model for the next turn. See [Provider connections](features/models.md#provider-connections).
_Avoid_: Model routing mode

**Security level**:
The operator's install-wide choice of shell authorization: Standard, Auto Review or Full Access. See [Security levels](features/safety.md#security-levels).

**Reviewer**:
Independent Jev judgments of a proposed shell action's risk, operator authorization, target correspondence and effect clarity using the captured execution scope. A review failure is distinct from a denial. See [Command review](features/safety.md#command-review).

**Background provider**:
The connected provider used for background work (inbox and Background sessions).
_Avoid_: Background model

**Temperament**:
An Agent's permanent personality: one primary and at most one secondary trait, stored at creation and expressed as manner without reducing quality. Changing it requires replacing the Agent.
_Avoid_: Persona, mood

**Working mood**:
Live operational state of an Agent (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) derived from active runs, inbox activity, pending approvals, and auto-pause health. Distinct from permanent Temperament.

**Agent loop**:
An operator-configured recurring schedule (interval or 5-field UTC cron) that dispatches prompts into a teammate's durable inbox when due, respecting `auto_pause`.

**Avatar**:
An Agent's deterministic procedural SVG avatar (`bots.avatar_json`), falling back to its uppercase display-name initial or ID. Main uses a fixed one (`circle` · `happy` · `blue`); the branded Dino mascot is not an Avatar.
_Avoid_: Icon, profile picture

### Sessions

**General session**:
A user conversation besides Main that the operator opened deliberately (source `session`) and that accepts new work. Only Main among agents lists or opens it. See [Chat with Main](features/chat.md).
_Avoid_: mobile session, side chat

**Agent session**:
An isolated conversation and tool execution context using an Agent definition. Each session keeps its own execution scope, trace and result.

**Steering request**:
A message the operator adds to Main's current turn to redirect its ongoing work, rather than starting another turn. It is not a Stop request or an answer to an approval or question card.
_Avoid_: Queued turn, interrupt-and-restart

**Managed command**:
A RushDino management operation whose execution owner retains its intent and unresolved outcome independently of the agent's conversation summary. Admission of work is not completion of that work.

**Background process**:
A long-running shell command (a dev server, a watcher, a long test run) the server keeps after the `bash` call that started it. See [Background processes](features/tools-and-commands.md#background-processes).

**Detached shell owner**:
A separate runtime worker that preserves an agent shell and its pending calls while the server is replaced. Its durable result reconnects the suspended tool call; cancellation and active execution time limits still apply.

**Launch token**:
A one-time secret, valid for two minutes, that `rushdino open` gets from the signed API and puts in the web app link (`?launch=`); opening the link spends it and starts a Browser session.
_Avoid_: login link, magic link

**Browser session**:
The signed, expiring credential the web listener (or the loopback dev gateway) issues when a Launch token is spent. The browser keeps it in origin-scoped storage and explicitly attaches it to API requests or the dictation WebSocket; cookies grant no authority. Never accepted on the API listener.

**Pairing code**:
A short-lived, non-secret verification code shown inside the desktop app during a challenge-bound pairing request and approved on the server (`rushdino pair approve`) so the desktop app receives its operator credential directly over Tailscale HTTPS into the OS keychain without exposing any secret to logs, terminals, or browsers.

**Server profile**:
A saved desktop connection target — either a remote RushDino server reached over Tailscale or a local managed server — keeping its endpoint in desktop config and its API secret in the OS keychain.

**Run**:
One tracked/traced execution: an agent request or delegation. This is the meaning used by runtime runs, and `/api/runs`.

### Documents and Memory

**Memory**:
The retained connections between past conversations, feedback and their context that help the agent respond to the present request; it includes source evidence and derived records. Every record is a SQLite row whose scope is General, one Build project or one bot. See [Shared by the team](features/memory.md#shared-by-the-team).

**Knowledge** (planned):
Files and folders the operator adds for the bots to look up, general or for one Build project, indexed by code and searched by passage. Material, never instructions; Dreaming does not write it. See [Knowledge](features/memory.md#knowledge).
_Avoid_: RAG, docs, library

**Memory evidence**:
An original message or feedback item that supports a remembered claim and lets the operator trace it back to its source.

**Short-term memory**:
New, recently used or frequently used Memory kept readily available for ongoing work.

**Long-term memory**:
Less frequently used Memory retained with its context and evidence and available for recall; this classification does not imply greater authority or importance.

**Memory context**:
The user and agent environment in which information applies, including its interaction and feedback relationships; changes to that context remain part of its history.

**Recall hint**:
A short, ephemeral pointer placed just before the user's message when Memory clearly relates to it: at most one Memory item, cut short, with the command to read further. See [Recall hint](features/context.md#recall-hint).

**Dreaming**:
The scheduled overnight or idle background pass that is the only writer of derived Memory and Guidance items, apart from the one-time import of the old Memory files. See [Dreaming](features/memory.md#dreaming).

**Pinned instruction**:
An explicit user instruction or correction that reaches briefs and Main's context in the user's own words without waiting for Dreaming, install-wide; a newer one on the same claim key supersedes it. Dreaming maintains it: it may rephrase it faithfully, merge, retire or delete it, keeping the user's original words in the changelog.

**Observation**:
An immutable record a dream extracts from a turn in the day's messages or work that carries feedback (a user correction or instruction, a rejected approval or a failed tool), linked to that turn and its speaker's provenance; foreground work writes none.

**Guidance item**:
One learned instruction in the form "when ‹condition›, ‹action›" with a target, evidence and Issue, admitted once it passes a comprehension test (the runtime prompt applies it to a held-out episode and not to a near-miss; it is dropped after two failed rephrases). Targets are `main`, `team`, `agent:*`, `skill:*` and `tool:*`; only `main` Guidance is delivered, and Dreaming applies items by itself, with a changelog entry and an operator undo. Applied items reach Main's prompt on subsequent turns. Dreams measure items, revert harmful ones, retire weak ones and keep each scope within its Guidance budget.
_Avoid_: Lesson

### Quality and improvement

**Span**:
A timed trace-tree step, from Main to one LLM or tool call.

**Purpose**:
Why an LLM call occurred (`chat`, `tool_loop`, `compaction`, `dreaming`, ...), recorded on its Span in daily rollups.

**Issue**:
The recurring failure a Guidance item addresses, named by one key so a dream proposes at most one item for it.
_Avoid_: Bug, incident

**Improvement**:
A proposed/applied skill, prompt, Memory, Guidance or preference change with evidence and revert.

**Context compaction**:
Summarizing older model context while retaining the full stored chat transcript and the latest exchange. Idle sessions throughout the system use Settings → General's enabled state, inactivity period and context threshold (default: enabled, 45 minutes, no minimum context occupancy); active or waiting work postpones it. See [Context](features/context.md).

**Developer mode**:
A per-browser web app setting, off by default, that shows the diagnostic tools: message traces, the context breakdown and sent request, the Activity Monitor, detailed Metrics tabs, the log level and the runtime home. It changes only what is shown, never what is recorded. See [Web app](features/web-app.md#developer-mode).
_Avoid_: Debug mode, advanced mode

### Operations and delivery

**Update maintenance**:
A short admission lease used by the managed service to check that work is idle
before replacing its backend. Existing work is not cancelled; the lease expires
if the update owner disappears.

**User notification**:
A durable intent to show a progress update (`send_user`) or a canonical outcome in its originating conversation; it never merges model history.
