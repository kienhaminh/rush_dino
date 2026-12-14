---
title: "Bots & Peer Rules"
description: "Peer bots stored in SQLite, self-declared operating rules, and how Dino and bots collaborate."
---

RushDino stores Dino and all peers in the SQLite `bots` table. Each bot has a permanent UUID. The server seeds Dino with the `main` slug and the protected `is_main` role. Main shares the [live system prompt](context.md#live-deterministic-system-prompt) builder and persistent conversation history mechanism with peers. The operator can edit Main on Home (`/chat`), in Settings, or via `POST /api/agents`. Main cannot be deleted. A fresh install starts with Dino alone—no specialist bots are pre-bundled.

<Info>**Status:** Built — includes peer bots, recurring loops, event triggers, team rooms, and silent sleep-time Dreaming.</Info>

## How it works

```mermaid
flowchart LR
  Op["Operator"] -->|message| Main["Dino (Primary Bot)"]
  Main <-->|"message_agent (in-process inbox)"| A["Bot A"]
  Main <-->|"message_agent"| B["Bot B"]
  A <-->|"message_agent / handoff (auto-wake)"| B
  UI["UI action"] --> BG["Background session (read-only)"]
```

## Rules

### Background sessions

- **A UI action gets its own session.** It never touches Main's draft, selection, transcript or queue.
- **Readable, not writable.** The operator sees the session's state, result and failure, and cannot write to it; it takes no follow-up message. Its result is delivered once, to the session.
- **The kind of action fixes the tools.** A request names a known kind, and each kind declares a short tool list. A session without a kind has no tools.
- **Never Main, and read-only.** A background session holds only `bash` and `read` with no in-process backend tools (`space` included) and no HTTP credentials; it cannot reach Main-only operations, lists and opens no session or run (its own included), and cannot send team messages.
- **Same safety as any run.** It follows the runtime guardrails and execution limits.

Why: UI actions in Main would block typed messages and mix machine-made prompts into the operator's conversation. Invisible sessions are rejected because the operator must see progress and failures. A background session reads untrusted content (a folder, a disk listing) with nobody watching; as Main it could manage RushDino or put words in the operator's chat, so its authority matches its read-only tool scope. Rejected: giving it the full agent tool set, since processes and inbox messages are writes no UI action needs.

### Definitions, rules, and sessions

- **One identity per bot.** The server assigns the UUID at creation. The roster exposes `id`, `slug`, `isMain` and the editable display `name`. Changing the name preserves the UUID. Reusing a deleted bot’s name or slug creates a fresh UUID with its own history, workspace, grants and service connections. The `main` route selects the primary bot.
- **Addressing bots.** Use `slug` to suggest a short address in `manage_bots create`. For work and edits use the UUID returned by creation or `team_tasks list_agents`. The server resolves supported human selectors before saving relationships. A request for a missing UUID can never resolve to a replacement by name.
- **Activity and attribution.** Messages, direct chats, assignments, reporting lines, routines, triggers, private lessons, pins, Dreaming, Space results, access grants and traces share the same bot UUID. A request, run, task or service retains its own ID linked to that bot. Historical UUIDs remain usable in trace and task filters after deletion.

- **Database-backed bot definitions.** The SQLite `bots` table stores display name, description, editable personality, operator rules, temperament, skills, portrait, Board claim tags, inbox settings and optional model overrides. An update preserves omitted fields. Model tiers are `fast`, `balanced` and `deep`. The operator can edit model and effort in Bot Info, through Main or with the CLI. New installations start with Dino alone. All bots can work on any Space within the active mission's bounds.
- **New bot portraits.** When creating a peer without an explicit avatar, RushDino selects an unused species and colour combination from 16 species and 16 colours. It favours less common colours and species, then uses the bot ID to break ties. Once all 256 combinations are taken, the least used pairs are eligible again. The choice is saved with the bot, including when several peers are created concurrently. The operator can deliberately reuse a pair. Creating another bot leaves existing portraits alone.
- **Full autonomy & bot self-management.** Runtime guardrails, protected credentials, mission-folder pinning, and tool scopes define the environment boundary; inside that boundary, every bot runs with full autonomy without per-bot `Oversight` gates (`hand_over`, `review`, `approve`) or operator-authored `Contract` boilerplate (`owns`, `anti_jobs`, `proof_requirements`). Bots manage learned self rules and seat notes through `memory` (`read_self`, `update_self_notes`, `update_self_rules`), backed by versioned SQLite storage and separate from operator-configured rules. They discover these learned records on demand. Configured skills are discovered on demand, and new peer bots inherit a model from the active connection unless assigned a model or tier, and start with `inbox_enabled: true`.
- **Shared runtime.** Main and peers use the same prompt builder, persistent history, usage tracing and enabled workspace tools. They discover teammates through `team_tasks`, coordinate through `message_agent` and work on Space files and Results through `space`. Each bot has a private workspace.
- **Start in chat.** The desktop asks for a name and optional portrait, then opens a direct conversation. A bot with a defined role introduces its responsibilities. A new bot without a role asks for its first job. Tell it which sources to use and when to ask before acting. It can save lasting directions from the operator's words as personal [instructions](memory.md) and revise them later. A one-off task stays out of the pin. The optional team-visible label is separate from those private instructions.
- **Adding a bot.** Any bot can propose a dedicated owner for recurring work. In a direct desktop conversation, the operator can ask any bot to create a teammate with a job, personality, skills, claim tags and appearance. Only Main can change reporting lines, model or inbox settings, or resume paused bots. Creating a bot grants no new authority over the team.
- **Role design.** When asked to staff a team, Main infers each bot's responsibilities, decisions and escalation points. It records lasting duties, relevant sources and handoffs in English in `rules`, chooses matching `claim_tags` and sets `reports_to` after creating the manager. It can assign installed skills for recurring work. One-off requests go to `team_tasks` or `message_agent` and leave the profile intact. For example, a PM can assign and review work for a Dev reporting to that PM. The Dev's rules can cover implementation, tests and escalation of scope changes. These examples are guidance for the model. There is no fixed role list.
- **Changing responsibilities.** In a direct desktop conversation, Main or a peer can read another teammate's editable personality and role with `manage_bots get` and merge the operator's changes using `update`. New rules apply on subsequent turns. Rules guide behavior. Reporting lines control Board rights, and the harness enforces tool and data access independently of prompt text.
- **Lifecycle.** In a direct desktop conversation any bot can delete one other peer or a list of exact peer IDs. Main and the acting bot are protected. A batch that includes either fails as a whole. The bot asks about ambiguous targets and acts on a clear request without a confirmation round. The [intent check](safety.md#operator-only-http) also applies when resuming an automatically paused peer. Inside one database transaction the server checks the reviewed roster against each account lifetime, detaches direct reports, clears pause state, disables old routines and event triggers, cancels peer checks, retires active personal pins, clears the current seat note and removes the bot definitions. This keeps team pins and historical records, including past notes. The server then fails undelivered inbox items, removes private workspaces and cleans up Telegram connections and tokens. Errors after database commit report incomplete cleanup. The signed operator routes remain available.
- **A session is not a sandbox.** Runtime guardrails, tool scope, and run cancellation apply to every session.

Why: storing bots in SQLite eliminates drift between disk templates and runtime state, avoids legacy `.toml` defaults breaking inbox delivery, and lets every bot share one self-managing autonomous runtime inside the host Security boundary.

### Live roster and recurring loops

- **Six working moods.** Every bot surfaces a live [Working mood](/glossary#organisation) (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) along with its active task, its current `activity` while a run is working (`reading` for read, search and fetch tools, `writing` for file writes and edits, `running` for shell commands, `talking` for messages to other bots, `thinking` otherwise), `pending_inbox_count`, pending user question count (`pending_approval_count` from `input_requests`, counted for the bot whose run asked, even when the question shows in Dino's chat), `last_completed_at`, its `last_outcome` (`success` or `failed`, from its latest finished run) with `last_outcome_at`, and `auto_pause` health, derived from tracked `runtime_runs` (covering both `main`'s `desktop`/session runs and tracked peer inbox runs with live tool events), `agent_messages`, and pending `input_requests`.
- **Recurring agent loops.** Operators can configure recurring schedules (an interval in seconds or a 5-field cron expression in `"UTC"` or `"local"` timezone, plus optional `quiet_if_empty`) on Dino (`main`) or any peer bot, and bots can manage routines in-process via `routines` (Main in non-channel, non-background operator turns manages routines across the team, peer bots manage only their own routines, and external-channel or read-only background turns cannot create, update, or delete routines). Local schedules advance strictly past the current timestamp across DST transitions. Schedules dispatch prompts into the bot's durable inbox when due or triggered manually, record durable `agent_loop_runs` history (`GET /api/agent-loops/:id/runs`), and synchronize completion/`quiet` (suppressing noisy deliverables, history writes, and task logs on `[NO_UPDATE]` or empty replies for both Dino and peer bots)/failure outcomes back from `InboxDispatcher`. Non-quiet peer routine deliverables route to `"operator"`, and `main` loops honor `model_tier` and propagate failures without being deadlocked by `auto_pause`. Peer loops still respect `auto_pause` and optional spend budgets (`skipped_paused`, `skipped_budget`).
- **Unified Attention List & Daily activity log.** `GET /api/attention` aggregates actionable items across pending questions (`questions` and `botId`/`byBot`), auto-paused bots, active blockers/review requests/questions, failed routines, and spend budget alerts. `GET /api/team-activity` supports filtering by specific calendar `date` (`YYYY-MM-DD`, with optional `until`), `kind`, `missionId`, `agent`, and `state` so operators can inspect any day's bot activity.

Why: live working moods let the operator tell at a glance whether a bot is researching, collaborating, waiting on a question, or paused without digging through raw transcripts, while inbox-backed recurring loops reuse the same durable queueing, tracing, and auto-pause safety bounds as interactive assignments.

### Sleep, wake, and event triggers

- **Private Board follow-ups.** In desktop chat with Main or a peer, or a general session with Main, the operator can request one assignment check or watch until someone takes a task. Use `follow_up` to list, reschedule, pause, resume or cancel checks in the same chat. Main alone can change scheduling for the entire installation. The scheduler runs through Main and delivers verified results to the originating chat. It reports a continuing condition once. Loss of the task or destination creates a blocker.
- When a chat turn proposes creating or changing a follow-up, Main checks the operator's current message in a separate request on the turn's model. That request sees the proposed action without the Board title or other chat history. The worker formats its later notification from the task ID, observed assignee and UTC observation time. Follow-up model calls use a tool-free request on direct provider connections, Claude CLI or Antigravity CLI. Codex CLI and OpenCode CLI currently lack this mode. A missing eligible connection leaves an existing goal pending.
- **Heartbeat is enabled at initialization.** Undated watches share the hourly review. Explicit deadlines enter the same durable inbox at the next dispatcher scan (every 15 seconds while running). Each check stays scoped to one Board task, one chat and one goal revision. An empty scan uses zero model calls. Disabling heartbeat persists across restarts and invalidates in-flight work. After downtime an overdue check records the actual observation time.
- **Durable delivery.** A keyed event carries one successful admission. A scheduled occurrence commits its inbox message, receipt and next time together. Manual “Run now” creates its own occurrence and preserves the next scheduled time. A peer reply and its request acknowledgement commit together. An interrupted peer turn with saved output can deliver it after restart. A process's recorded terminal result can likewise be delivered after the worker or engine returns.

- **Asleep by default, awake on trigger.** A bot with no active run and no pending inbox work stays asleep (`idle`) with zero background turns or polling; its definition and multi-turn history stay durable in SQLite until a trigger wakes it.
- **Event triggers.** Alongside operator messages, peer `message_agent` deliveries, external channels, and opt-in recurring loops, operator-configured event triggers normalize external or local events into bounded inbox dispatches with explicit trust framing (`external` vs `operator`), event filtering, deduplication keys, per-trigger cooldowns, spend-budget gating, and isolated conversation lanes—waking only the addressed bot when an event is actionable. Triggers are API-only (`/api/event-triggers`): the app has no screen for them, because waking bots must not need manual setup. External trigger lanes are excluded from Dreaming's operator feedback extraction so untrusted payloads never become Guidance.
- **Background processes wake Dino by themselves.** When a background process Dino started ends on its own (exit, or a signal from outside) after the turn that started it, and no read (get, logs, wait) has shown Dino the end, the system queues one `process_ended` inbox wake from `system:process` into the chat the process came from, carrying the exit status and last output lines framed as data. Stops someone chose, timeouts, resets, shutdowns, operator processes, and teammates' processes (which stop with the teammate's turn) wake no one.
- **New bots greet the operator first.** When a peer bot is created (in the app, through the API, or via `manage_bots`), the system queues one `greeting` inbox wake from `system:greeting`, and the bot writes its own short self-introduction, which reaches the operator in its chat. Bots that already existed, Main, bots with their inbox off, and creations that pass `greet: false` are not greeted. Chats never show the `system:` wake itself, only the bot's answer.
- **Silent upgrades while sleeping.** Background maintenance—Dreaming, idle context compaction, and idle-gated Guidance or approved skill commits—updates a sleeping bot's durable Brain state without waking the bot or appending synthetic messages to its chat. On its next real trigger, the bot can discover the updated Brain state through its tools.

Why: event-driven wake avoids polling waste and reaction latency, while silent sleep-time upgrades let bots improve continuously without interrupting ongoing conversations or burning extra wake-up turns.

### Peer messaging

- **One mechanism for all bot coordination.** Dino and peer bots coordinate work and handoffs exclusively in-process through `message_agent` (and shared `/board` cards via `team_tasks`); `POST /api/agents/:id/assign` remains strictly for operator desktop app / CLI direct messages to a bot, and `POST /api/agents/:id/handoff` is removed.
- **Typed message contract.** A message carries `kind` (`request`, `handoff`, `question`, `deliverable`, `review_request`, `blocker`), `expected_proof`, `boundaries`, and `artifact_refs`. Every bot runs autonomously without `oversight_override` gating.
- **Context and provenance propagation.** Every message carries `mission_id`, `root_chat_conversation_id`, and `root_run_id`.
- **Auto-wake and reply routing.** Bots default to `inbox_enabled: true` and wake automatically on pending messages. When a bot finishes a message from Dino or messages `main`, the dispatcher automatically wakes Dino on the originating chat lane (using untrusted agent-turn framing so peer bot text never forges operator authority or Pinned instructions) to verify proof and synthesize one answer. Replies between bots wake the requesting bot once per hop (never replying to a reply). When a peer bot's inbox run fails on a transient provider/network error, the server retries it once with backoff; if a teammate task still fails, the server posts a `blocker` (bounded by `max_mission_hops`) to the bot that gave the task: the sender waiting on its answer (not a reply, deliverable or blocker), when that bot's inbox is on and it is not auto-paused. That blocker is a reply to the failed task, so it wakes the giver, which recovers it (a new request, another teammate, or doing it itself) or tells whoever gave it the work; its answer to the blocker never wakes the failed bot. Otherwise, for work Dino gave or a chat started, the blocker goes to `main`'s inbox and wakes Dino on the originating chat lane so Dino can recover, reassign, or update the operator. An operator abort of a teammate run (or of any run above it) is not a failure: the message is marked `failed` with "cancelled by the operator", its Kanban task is `blocked`, and no blocker, Main wake-up, or `auto_pause` count follows.
- **Channel turns.** A message from an outside chat reaches the bot chosen to answer it as an inbox message from `channel:<id>` with a server-built channel card, on a lane of its own per channel, and its final answer goes back into that chat; see [Channels](channels.md).
- **Loop and cycle bounds.** Self-messaging is refused. Two bots may trade at most 4 new messages in 10 minutes (`pair_streak`); Main counts too when a teammate's message woke it, and is exempt only in a turn the operator started. Parallel `message_agent` calls in one response are checked one at a time, so they cannot pass the streak together. A `mission_id` stops at `max_mission_hops` (12) or at 36 team messages, whichever comes first, to prevent runaway loops.
- **Restart, reload, and bot deletion reconciliation.** Any `processing` inbox message interrupted by a server restart or background-worker stop/reload is reconciled to `failed` (never blindly replayed so tool side effects do not repeat), syncing linked recurring loop runs (`failed`) and Kanban tasks (`blocked`) without incrementing `auto_pause`. For interrupted teammate tasks, the server queues one `blocker` per mission, routed like a failed task's from the task closest to the originating chat (same bounds), so its giver, or Dino, checks what was already done and resumes, reassigns, or simplifies the work (Dino then gives the operator the final result). Deleting a bot fails any undelivered (`pending` or `processing`) inbox messages addressed to it, senders do not remain in `collaborating` for messages queued to an auto-paused recipient or to one waiting on the operator's answer, nor for a `blocker` they sent, and a bot's own reply (a message with `reply_to_message_id`) never keeps it `collaborating` while the recipient has yet to read it.
- **Queueing and isolation.** Inbox work queues per bot and originating conversation. Work from different conversations runs side by side; messages from one conversation keep their order. Each bot runs in its own workspace folder.

### Team rooms

- **Choose a room for shared decisions or dependent work.** The bot opening `team_room` leads and invites 1 to 5 teammates (excluding Main). By default the server moves from independent analysis through up to two critique rounds, a decision, work, delivery and closure. With a ready plan the lead can pass `discuss: false`, `decision` and `tasks` to start work directly.
- **Task context follows the assignment.** Only a board delivery receives unseen notes for its task. Other work, backlogs and open rooms are available through `team_tasks` and `team_room` on demand.
- **Each step is an inbox wake.** The server wakes a bot for a step with an inbox message from `system:room` (kind `room`), so steps queue, run, retry and show presence like any inbox work. The turn's input is built from the room when it starts, and the bot's final answer becomes its post for that step; nothing is sent back to the sender. Room traffic never goes through `message_agent`, so the pair limit does not apply and room wakes do not count toward a mission's 36 messages; a room has its own budget instead.
- **When discussion is enabled**, every member writes its analysis without seeing the others'. Once all have posted (two or more analyses), each evaluates the evidence and raises issues that could change the decision; the lead may ask for one more round with `continue_debate`. Members that do not answer within 10 minutes are left behind, with a note.
- **The lead decides and splits the work.** With `decide`, the lead posts its decision and creates ordinary board tasks with `depends_on`, `areas`, `expected_proof` and a reviewer (named, picked by the room among the members who are not the assignee, or `none`). Dino may assign any teammate; a peer lead only itself, the room's members, and bots it manages. Tasks wait for each other: the room starts each one when everything it depends on is done, and tasks with nothing to wait for run side by side. Room tasks never start from a bot's own board.
- **Review follows the plan.** Unless the lead selected `none`, a task its bot marks done (or leaves in progress) goes to its reviewer, who passes it or sends it back with notes through `team_room` `review`. A task sent back more than twice, or blocked, wakes the lead to decide again, reassign, drop it, or finish early.
- **One answer.** When every task is done, the lead checks the work against the done criteria and writes one answer, which closes the room. Dino's answer shows in the operator's chat; a peer lead's answer goes to whoever asked it (the operator, Main, or a bot). A lead step that fails ends the room and says so.
- **Bounds.** At most 6 bots per room, 3 open rooms per lead, 20 tasks, 60 posts, and 40 member turns per room; once the turns run out the room goes to the answer with what is done. A lead that ends its decide turn without deciding is reminded once; after that its answer is taken as the decision. Closing a room takes off the board the tasks that never started. A room cannot be opened from an outside channel turn or from inside a room step.
- **In the app.** A room appears as a card in its originating chat. The card shows members, current progress and any blocked task count. Expand it to see each task, its status and reviewer, and the discussion. The room's own wakes never show in the chat. Posts are written by bots, and every room turn treats them as information, not as the operator's instructions.

Why: messaging bots one by one leaves only the sender with the whole picture and caps debate at a few replies, and split tasks had no order or check. A room gives every member the same brief and record, keeps analyses independent so bots do not simply agree with the first answer, and ties task order and review to the board the team already uses, while the operator still gets one answer.

### One answer

- **One answer.** Main turns teammate results into one operator-facing answer instead of forwarding or concatenating reports.
- **Evidence stays.** Raw replies remain in the teammates' sessions, inbox history and traces; the full original is shown only when the operator asks.
- **Background sessions deliver their own result** and are not synthesized by Main.

Why: forwarded reports read as several voices and bury the answer. Work that went through Main comes back as one answer while the evidence stays traceable.

## Related

<CardGroup cols={2}>
  <Card title="Teammate model tiers" icon="microchip" href="/features/models#teammate-model-tiers">The model tier a teammate runs on.</Card>
  <Card title="Safety" icon="shield-halved" href="/features/safety">The runtime guardrails every session follows.</Card>
  <Card title="Chat" icon="comments" href="/features/chat">The conversation team work reports back to.</Card>
  <Card title="Glossary" icon="book" href="/glossary">Agent, Mission, Background session and the other terms used here.</Card>
</CardGroup>

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/` | SQLite `bots` table schema and the primary bot |
| `crates/agent/src/agent_manager/` | DB-backed bot definitions and workspace isolation |
| `crates/agent/src/agent_progress/` | Live working moods, activity and outcomes |
| `crates/agent/src/agent_loops/` | Recurring agent loop store, schedule parser, and dispatcher |
| `crates/agent/src/tools/message_agent.rs` | The `message_agent` tool |
| `crates/agent/src/agent_message_store/` | Durable mission and message store |
| `crates/agent/src/team_inbox.rs` | Peer messaging rules and loop bounds |
| `crates/agent/src/inbox_dispatcher/` | Dispatch of queued inbox work, loop heartbeat, and Main wake-up |
| `crates/agent/src/process_wake.rs` | Waking Dino when its background process ends unseen |
| `crates/agent/src/team_room/`, `crates/agent/src/tools/team_room.rs` | Team rooms: steps, wakes, budgets, turn input, and the `team_room` tool |
| `crates/server/src/routes/team_rooms.rs` | Read-only team room routes for the app |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/agent_workspace_service.rs` | Bot workspace, offline manager, skill, and view mapping service |
| `crates/server/src/attention_service.rs` | Operator attention inbox aggregation service |
| `crates/server/src/routes/agents.rs` | Bot runtime, image generation, and management routes |
| `crates/server/src/routes/system.rs` | System summary, capabilities, MCP status, and attention inbox routes |
| `crates/server/src/routes/agent_loops.rs` | Recurring bot loop CRUD and run routes |
| `crates/server/src/routes/runs.rs` | Run, session, and UI background run admission/listing routes |
| `crates/desktop/src/views/chat/bot_form.rs`, `crates/desktop/src/views/chat/inspector.rs`, `crates/desktop/src/views/chat/avatar.rs`, `crates/desktop/src/views/routines` | Bot editor, avatars and moods, and recurring loops on Home |
| `crates/desktop/src/views/chat/team_room_card.rs` | The team room card in the chat |
