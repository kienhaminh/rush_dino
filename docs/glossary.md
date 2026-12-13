---
title: "Glossary"
---

Canonical vocabulary for the RushDino product: the agents it runs and what they work with. `(planned)` distinguishes
design intent from shipped behavior; [the architecture](architecture.md) describes
ownership and lifecycle contracts.

## Language

### Organisation

**Hybrid Space**
A Space with a server folder and a linked desktop folder. The desktop owns files under `@local/`. The server keeps their catalog and file chats.

**Space**:
A named place the operator creates for files and bot deliverables, backed by RushDino storage or a linked folder. It holds files of many kinds (canvas, song, video project, footage, doc, code, text, image, PDF, audio); each opened file has its own team chat, and the Space lists the Results the bots saved there. See [Spaces](features/spaces.md). An agent's working folder is a "workspace" in code, a different thing.
_Avoid_: Workspace (an agent's working folder in code), project, package, plugin

**Channel**:
One chat outside RushDino that a bot sits in, such as a Telegram group, topic or a DM with someone other than the operator; `pending`, `active`, `paused` or `blocked`. See [Channels](features/channels.md).
_Avoid_: Room, conversation (a RushDino transcript)

**Channel account**:
A bot's own identity on one outside platform, such as its Telegram BotFather token. Belongs to exactly one bot.
_Avoid_: Integration, connector

**Connector**:
An MCP server the operator added, such as Gmail, Google Drive or GitHub, whose tools bots can call; signed in with OAuth when it asks, and open to Main and the bots chosen for it. See [Tools and commands](features/tools-and-commands.md#mcp-servers).
_Avoid_: Integration, plugin, app

**Seat**:
A bot's role in an outside chat. The `lead` maintains the summary, a `member` can participate in the discussion, and an `observer` listens. Both speaking roles can answer a Telegram group greeting or an addressed message.

**Channel summary**:
The lead bot's one-line headline and short paragraph about what a channel is about, written in that channel's own turns. Untrusted outside text shown on the operator's Channels page.

**Channel card**:
The server-built description of where a channel turn is happening (platform, channel, seat, sender and role, limits, operator notes), added to every channel turn.

**Participant**:
A person on an outside platform, with a platform-wide role: `operator` (recognised from pairing), or `staff`, `customer` or `blocked`, which Dino (Main) sets when the operator asks in an operator conversation.
_Avoid_: User (the operator), member (a seat role)

**Canvas**:
A file of a Space: a `*.canvas` folder whose subfolders are pages and whose `.svg` and `.html` files are frames. See [Files and kinds](features/spaces.md#files-and-kinds).
_Avoid_: Design file, document

**Frame**:
One self-contained SVG or HTML file on a page of a canvas.
_Avoid_: Artboard, screen

**Result**:
Something the bots made for a Space, listed in its Results: a file of the Space or a link, with a title, a summary, the bot and the chat it came from. See [Results](features/spaces.md#results).
_Avoid_: Output, artifact, deliverable

**Video project**
A `.rdvideo` file in a Space that records edits, source paths, the output mode and timed text. The original footage stays in separate files. See [Video editing](features/spaces.md#video-editing).

**Song** (planned):
A `*.song` file of a Space: one sung voice (a key, a meter, a tempo, a line of notes with lyrics attached note by note) and an optional arrangement, in RushDino's `.song` JSON format. The file kind and format exist; the checks are planned. See [Music](features/music.md).

**Fit flag** (planned):
A mark the song checker puts on a syllable whose tone or stress fights its note, or on a melody note or chord that fights the harmony. It does not block a save; the operator decides.

**Arrangement** (planned):
In a song, what plays under the sung voice: chords, a style, the accompaniment, bass and drum parts code generates from them, and a mix per track. The operator can edit the arrangement and melody in the studio and ask the file team to change notes, lyrics or chords. See [Arrangement](features/music.md#arrangement).

**Team**:
The peer Bots in the workspace: Dino (`main`) as the Primary Bot and any bots created by the operator or other bots. A new install starts with Dino alone.
_Avoid_: Herd, crew, subordinate

**Bot identity**

A UUID assigned once to one bot, including Main. A slug is its short address. The operator can edit the display name. The primary role comes from `is_main`.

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
A bot's learned self rules and versioned seat notes (`bot_seat_notes`), maintained autonomously via `memory` (`read_self`, `update_self_notes`, `update_self_rules`) inside the host safety boundary and discovered on demand. These are separate from operator-configured rules.

**Write scope**:
An area a teammate may change: its workspace, or the temporary directories shared by agent shells in one runtime home. See [Team messaging](features/team.md#peer-messaging).

**Team room**:
A request worked by a lead bot and the teammates it invites, through fixed steps the server moves on: each member's own analysis, critique, the lead's decision split into board tasks that wait for each other, a review of every task, and one answer. See [Team rooms](features/team.md#team-rooms).
_Avoid_: Channel (an outside chat), group chat

**Mission**:
One linked chain of inter-agent messages (`mission_id`) started from a turn, carrying the originating chat, verified operator task provenance, and a bounded hop count (`max_mission_hops`).

**Model tier**:
A capability level (`fast`, `balanced`, `deep`) set in a bot's or loop's settings. See [Teammate model tiers](features/models.md#teammate-model-tiers).
_Avoid_: Model level, model size

**Model selection**:
A bot can inherit the active connection’s model or use a saved choice. The desktop picker saves an explicit choice. An override applies to one run. See [Provider connections](features/models.md#provider-connections).
_Avoid_: Model routing mode

**Background provider**:
The connected provider used for background work (inbox and Background sessions).
_Avoid_: Background model

**Temperament**:
An Agent's permanent personality: one primary and at most one secondary trait, stored at creation and expressed as manner without reducing quality. Changing it requires replacing the Agent.
_Avoid_: Persona, mood

**Working mood**:
Live operational state of an Agent (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) derived from active runs, inbox activity, pending user questions, and auto-pause health. Distinct from permanent Temperament.

**Agent loop**:
An operator-configured recurring schedule (interval or 5-field UTC cron) that dispatches prompts into a teammate's durable inbox when due, respecting `auto_pause`.

**Event trigger**:
An API-configured event rule (no app screen) (webhook payload, local workspace/git event, or alert) with filter, dedupe, cooldown, and explicit trust framing (`external` vs `operator`) that normalizes an incoming event into a bounded inbox dispatch to wake a sleeping bot. See [Sleep, wake, and event triggers](features/team.md#sleep-wake-and-event-triggers).

**Avatar**:
A bot’s locally drawn 2D dinosaur portrait. The desktop reads its species, expression and colour from `bots.avatar_json` and derives missing values from the bot ID. Main defaults to a happy blue T. rex (`circle` · `happy` · `blue`). The branded Dino mascot is a separate asset.
_Avoid_: Icon, profile picture

### Sessions

**General session**:
A user conversation besides Main that the operator opened deliberately (source `session`) and that accepts new work. Only Main among agents lists or opens it. See [Chat with Main](features/chat.md).
_Avoid_: mobile session, side chat

**Agent session**:
An isolated conversation and tool execution context using an Agent definition. Each session keeps its own execution scope, trace and result.

**Steering request**:
A message the operator adds to Main's current turn to redirect its ongoing work, rather than starting another turn. It is not a Stop request or an answer to a question card.
_Avoid_: Queued turn, interrupt-and-restart

**Managed command**:
A RushDino management operation whose execution owner retains its intent and unresolved outcome independently of the agent's conversation summary. Admission of work is not completion of that work.

**Background process**:
A long-running shell command (a dev server, a watcher, a long test run) the server keeps after the `bash` call that started it. See [Background processes](features/tools-and-commands.md#background-processes).

**Connect code**:
A one-time `rdc1-…` code carrying a remote server's address, a random token and, for a server's own certificate, that certificate's pin; pasted into the desktop app, it registers that desktop's device key. Made by `rushdino connect-code`, by **Add a computer** in Settings › Server, or set as `RUSHDINO_SETUP_CODE`. See [Remote hosting and pairing](features/operations.md#remote-hosting-and-pairing).

**Device key**:
The Ed25519 key a desktop app makes for one remote server and stores in an owner-only file on Mac or the platform credential store on other release builds; the server knows the desktop by its public half and can revoke it alone.

**Pairing code**:
A short-lived, non-secret verification code shown inside the desktop app during a challenge-bound pairing request and approved on the server (`rushdino pair approve`) or on a connected desktop; approval registers the desktop's device key without exposing any secret to logs, terminals, or browsers. Not offered on the remote port.

**Remote port**:
The server's second listener for desktops on other computers (`[remote]`, default TCP 28843): HTTPS with the server's own pinned certificate (`tls`) or plain HTTP behind an HTTPS edge (`edge`). It admits only device signatures and connect codes, and shuts out an address after repeated failures. See [Remote hosting and pairing](features/operations.md#remote-hosting-and-pairing).

**Server profile**:
A saved desktop connection target — either a remote RushDino server reached over HTTPS (its remote port, or Tailscale) or a local managed server — keeping its endpoint and any pinned certificate in desktop config and its device key (or, for profiles from before device keys, the API secret) separately in the desktop credential store.

**Run**:
One tracked/traced execution: an agent request or delegation. This is the meaning used by runtime runs, and `/api/runs`.

### Documents and Memory

**Memory**:
The retained connections between past conversations, feedback and their context that help the agent respond to the present request; it includes source evidence and derived records. Every record is a SQLite row whose scope is General, one Space or one bot. See [Shared by the team](features/memory.md#shared-by-the-team).

**Library** holds a Space’s original files, working files and versioned deliveries.

**Knowledge** holds durable OKF Markdown pages about a subject, procedure or policy. A Space owns each page. Sharing selects an exact revision for the team catalogue. [Knowledge](features/memory.md#knowledge)

**Handoff** is a revisioned note left for a bot in a chat, mission or Space. Writing it does not wake the recipient. The next matching turn receives the permitted context.

**Memory evidence**:
An original message or feedback item that supports a remembered claim and lets the operator trace it back to its source.

**Context window** contains the messages, applicable policies and evidence supplied to one model turn.

**Memory temperature** describes how recently or frequently a Memory is recalled. Older records retain their scope and evidence. Knowledge promotion is a separate, reviewed decision.

**Memory context**:
The user and agent environment in which information applies, including its interaction and feedback relationships; changes to that context remain part of its history.

**Dreaming**:
A scheduled overnight or idle background pass. Each bot learns with its working model. Main synthesizes team Guidance from reviewed nominations. The pass updates durable Memory and Guidance silently and can apply verified skill revisions. The [proposal history](features/memory.md#proposal-history) records both accepted and rejected changes. See [Dreaming](features/memory.md#dreaming).

**Pinned instruction**:
A standing instruction saved in the operator’s own words by the bot in the conversation. It applies to that bot by default, or to the whole team when the operator says so. A newer instruction on the same topic supersedes the older one in that scope. See [Memory](features/memory.md#provenance-and-pinned-instructions).

**Observation**:
An immutable record a dream extracts from a turn in the day's messages or work that carries feedback (a user correction or instruction, or a failed tool), linked to that turn and its speaker's provenance; foreground work writes none.

**Guidance item**:
One learned instruction in the form "when ‹condition›, ‹action›" with a target, evidence and Issue, admitted once it passes a comprehension test (the runtime prompt applies it to a held-out episode and not to a near-miss; it is dropped after two failed rephrases). Dreaming delivers Guidance to Main, a named bot, or the whole team. A shared lesson can come from one bot when its reviewed evidence establishes a practice that applies across bots and the wording passes team review. Bots can discover eligible Guidance on demand. Dreaming journals changes and the operator can undo them. Skill and tool targets are reserved. Dreams measure items, revert harmful ones, retire weak ones and keep each scope within its Guidance budget.
_Avoid_: Lesson

### Quality and improvement

**Span**:
A timed trace-tree step, from Main to one LLM or tool call.

**Purpose**:
Why an LLM call occurred (`chat`, `tool_loop`, `compaction`, `dreaming`, ...), recorded on its Span in daily rollups.

**Task diagnostics**
The harness groups each bot’s continuous work into one task with separate traces for its requests. A diagnostic issue groups comparable tasks that show the same signal for Dreaming to investigate. See [Task diagnostics and impact](features/memory.md#task-diagnostics-and-impact).

**Issue**:
The recurring failure a Guidance item addresses, named by one key so a dream proposes at most one item for it.
_Avoid_: Bug, incident

**Improvement**:
A proposed/applied skill, prompt, Memory, Guidance or preference change with evidence and revert.

**Self-Improvement Memory**:
Dreaming's structured ledger of past improvement attempts (`Issue`, edit rationale, predicted vs. observed outcome, target bot and model) used to prevent repeated regressions and re-verify model-bound guidance when a bot's model changes. See [Self-Improvement Memory (SIM)](features/memory.md#self-improvement-memory-sim).

**Learning agenda**:
A bounded queue of recurring unresolved tool failures or operator-queued gaps processed by Dreaming for offline, quarantined web research. See [Gap-driven web research](features/memory.md#gap-driven-web-research).

**Research brief**:
A cited, `third_party`-tagged synthesis of multiple web sources produced offline by Dreaming under spend limits and injection linting; never writes prompts, Guidance, or skills directly.

**Golden eval suite**:
An operator-owned declarative evaluation suite covering core paths, failure holdouts, near-miss negatives, and invariant stress cases used to A/B gate Skill/SOP proposals before applying them.

**Context compaction**:
Summarizing older model context while retaining the full stored chat transcript and the latest exchange. Idle sessions throughout the system use `[auto_compaction]` in `config.toml` for the enabled state, inactivity period and context threshold (default: enabled, 45 minutes, no minimum context occupancy); active or waiting work postpones it. See [Context](features/context.md).

**Developer mode**:
A desktop app setting, off by default, that shows the diagnostic tools: message traces, the context breakdown and sent request, the Activity Monitor, detailed Metrics tabs, Brain's Learning tab and the read-only configuration. It changes only what is shown, never what is recorded. See [Desktop app](features/desktop-app.md#developer-mode).
_Avoid_: Debug mode, advanced mode

### Operations and delivery

**Update maintenance**:
A short admission lease used by the managed service to check that work is idle
before replacing its backend. Existing work is not cancelled; the lease expires
if the update owner disappears.

**User notification**:
A durable intent to show a progress update (`send_user`) or a canonical outcome in its originating conversation; it never merges model history.
