---
title: "Bots & Peer Rules"
description: "Peer bots stored in SQLite, self-declared operating rules, and how Dino and bots collaborate."
---

RushDino stores Dino and all peers in the SQLite `bots` table. Each bot has a permanent UUID. The server seeds Dino with the `main` slug and the protected `is_main` role. Main shares the [live system prompt](context.md#live-deterministic-system-prompt) builder and persistent conversation history mechanism with peers. The operator can edit Main on Home (`/chat`), in Settings, or via `POST /api/agents`. Main cannot be deleted. A fresh install starts with Dino alone—no specialist bots are pre-bundled.

<Info>**Status:** Built — includes peer bots, recurring loops, event triggers, group chats, and silent sleep-time Dreaming.</Info>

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

- **Direct coordination.** Dino and peer bots coordinate private handoffs in-process through `message_agent` (and shared `/board` cards via `team_tasks`); `POST /api/agents/:id/assign` remains strictly for operator desktop app / CLI direct messages to a bot, and `POST /api/agents/:id/handoff` is removed.
- **Typed message contract.** A message carries `kind` (`request`, `handoff`, `question`, `deliverable`, `review_request`, `blocker`), `expected_proof`, `boundaries`, and `artifact_refs`. Every bot runs autonomously without `oversight_override` gating.
- **Context and provenance propagation.** Every message carries `mission_id`, `root_chat_conversation_id`, and `root_run_id`.
- **Auto-wake and reply routing.** Bots default to `inbox_enabled: true` and wake automatically on pending messages. When a bot finishes a message from Dino or messages `main`, the dispatcher automatically wakes Dino on the originating chat lane (using untrusted agent-turn framing so peer bot text never forges operator authority or Pinned instructions) to verify proof and synthesize one answer. Replies between bots wake the requesting bot once per hop (never replying to a reply). When a peer bot's inbox run fails on a transient provider/network error, the server retries it once with backoff; if a teammate task still fails, the server posts a `blocker` (bounded by `max_mission_hops`) to the bot that gave the task: the sender waiting on its answer (not a reply, deliverable or blocker), when that bot's inbox is on and it is not auto-paused. That blocker is a reply to the failed task, so it wakes the giver, which recovers it (a new request, another teammate, or doing it itself) or tells whoever gave it the work; its answer to the blocker never wakes the failed bot. Otherwise, for work Dino gave or a chat started, the blocker goes to `main`'s inbox and wakes Dino on the originating chat lane so Dino can recover, reassign, or update the operator. An operator abort of a teammate run (or of any run above it) is not a failure: the message is marked `failed` with "cancelled by the operator", its Kanban task is `blocked`, and no blocker, Main wake-up, or `auto_pause` count follows.
- **Channel turns.** A message from an outside chat reaches the bot chosen to answer it as an inbox message from `channel:<id>` with a server-built channel card, on a lane of its own per channel, and its final answer goes back into that chat; see [Channels](channels.md).
- **Loop and cycle bounds.** Self-messaging is refused. Two bots may trade at most 4 new messages in 10 minutes (`pair_streak`); Main counts too when a teammate's message woke it, and is exempt only in a turn the operator started. Parallel `message_agent` calls in one response are checked one at a time, so they cannot pass the streak together. A `mission_id` stops at `max_mission_hops` (12) or at 36 team messages, whichever comes first, to prevent runaway loops.
- **Restart, reload, and bot deletion reconciliation.** Any `processing` inbox message interrupted by a server restart or background-worker stop/reload is reconciled to `failed` (never blindly replayed so tool side effects do not repeat), syncing linked recurring loop runs (`failed`) and Kanban tasks (`blocked`) without incrementing `auto_pause`. For interrupted teammate tasks, the server queues one `blocker` per mission, routed like a failed task's from the task closest to the originating chat (same bounds), so its giver, or Dino, checks what was already done and resumes, reassigns, or simplifies the work (Dino then gives the operator the final result). Deleting a bot fails any undelivered (`pending` or `processing`) inbox messages addressed to it, senders do not remain in `collaborating` for messages queued to an auto-paused recipient or to one waiting on the operator's answer, nor for a `blocker` they sent, and a bot's own reply (a message with `reply_to_message_id`) never keeps it `collaborating` while the recipient has yet to read it.
- **Queueing and isolation.** Inbox work queues per bot and originating conversation. Work from different conversations runs side by side; messages from one conversation keep their order. Each bot runs in its own workspace folder.

### Group chats

- A group keeps its own history across requests. The operator can create one under **Groups** or ask a bot in a direct desktop chat to create it with `group_chat`. The creator joins automatically. The operator and the group's lead can change its title, membership, lead and linked Space. Transfer leadership before removing the lead.
- **One shared conversation.** Group chat lets people communicate. Bots decide how to organize work within their roles and permissions. The creator usually sends the opening message. No separate discussion, task, routine or operator message is required. A lead manages membership and settings. Any member can contribute.
- **Addressing.** An explicit member mention targets that member, taking priority over the reply parent. Otherwise a reply targets the original author if still a member bot. Mentions of yourself or the operator alone wake nobody. A message with neither a recognized mention nor a parent invites up to four other bots with enabled inboxes, including Main if present. In larger groups, rank by word overlap with slugs, descriptions and claim tags, rotating ties. Each invited bot decides whether it has something useful to add. An invitation can cost a model call even if nothing is posted.
- **Participation.** The final answer appears as a reply in the same transcript. A bot can return exactly `[NO_REPLY]` to acknowledge delivery without posting. The runtime also suppresses repeated identical answers by the same bot to the same initiating message. Automatic replies share a ceiling of 12 deliveries per initiating message, with no fixed allocation per bot. Legacy silent notes wake nobody.
- **Starting a conversation.** Direct desktop turns and peer bots handling an internal teammate request or handoff can use `group_chat` to find a group or create one and use `send_message`. The peer assignment grant excludes replies, routines, triggers, group turns and messages with outside provenance. It only grants list, get, create and send. An assigned group card permits reading, sending and completing that card within its group. In a group turn, the bot replies through its final answer. It cannot open another group or duplicate its answer by calling send.
- Each wake includes the assigned message, quoted parent when available, recent group history, roster and Space reference. Each bot has a separate execution history per group. A bot can read only groups it belongs to, and `group_chat` in a group turn is scoped to that group. Removing a member cancels its pending group deliveries. Rejoining does not revive them.
- The group shows linked Kanban cards. Creating a card and dispatching it are separate actions. The usual board permissions apply.

### Coordinating work

- **Choose the simplest useful interaction.** A bot can finish its own work, ask a teammate privately through `message_agent`, or use a group when a shared record or discussion helps. Reuse a relevant group when appropriate. A group can outlive any one assignment. There is no required sequence of meetings, tasks or reviews.
- **Work within the organization.** Consult `team_tasks my_board` for assignments, manager and direct reports. Use `request_work` to ask another branch for help. A job description guides behavior. It does not grant access. Before assigning work, check `inbox_enabled` and `auto_paused` in `list_agents` or `get_agent`.
- **Give decisions to the people doing the work.** For substantial work, use the relevant expertise early. Agree on the outcome, scope, sources and how to verify it. A handoff should identify what changed, the evidence and any unresolved issue. Use a Board card to track ownership. Review and dependency handoffs are explicit actions by the team.
- **Share documents.** Use a shared Space for a durable proposal, working document or report. Link the relevant file or Result in the conversation. Ask for operator review when requested or when an unresolved decision would materially change the outcome. Wait for the operator's decision before acting on such a proposal. Routine or already approved work can proceed. This is guidance, not a separate approval state.
- **Legacy work.** The Team Room scheduler and tool have been retired. The upgrade preserves historical records, closes old rooms, stops pending scheduler messages and marks unfinished cards blocked with a note. Review the prior work before reassigning cards. Existing policy memberships continue to apply.

### Waiting for work

- On an assigned card in progress, blocked or in review, its assignee can call `team_tasks wait_for` with the card ID, a reason in `note` and exactly one signal. `dependency_id` waits for a visible, assigned open card to finish. Circular dependencies are rejected. `agent_id` waits for a new note from that bot or `operator` on this card. `review_id` waits for a [document review](spaces.md#document-review) requested by the assignee. Registering a wait does not send a request or grant permission to write a note.
- The card stays blocked. On its regular scan (15 seconds in production), the inbox dispatcher checks durable signals without a model call. It waits for the previous delivery to end, then creates a single continuation and updates the card in the same transaction. A decision means read the evidence again, including changes requested or a superseded document. It never approves work automatically.
- An optional RFC3339 `due_at` queues one blocker for the current manager or Main if input is late. Input can still arrive after the deadline. A paused bot or a bot with its inbox off does not resume while unavailable. `cancel_wait` disarms an assignee's wait and leaves the card blocked. Changing its owner or status supersedes a wait. Removing or reassigning the prerequisite cancels the dependency. A pending continuation is invalidated if its assignment changes. A running operation may already have begun.
- `team_tasks get`, the operator task list and task detail include the latest wait, reason and outcome. Earlier changes leave task notes. One active wait per card keeps the condition explicit. A normal chat reply alone does not satisfy a note wait.

### Temporary Board access

Only the operator can issue, list and revoke temporary grants at `/api/tasks/board-grants`. A read grant covers cards currently assigned to one bot. An edit grant also allows edits on that board and notes. Moving, splitting, dispatching, deleting, changing reporting lines and controlling auto-pull still require independent authority. Grants never extend to the holder's reports. `my_board` includes the acting bot's effective temporary access. New tool calls check revocation and expiry. Revocation does not interrupt an operation already underway. Grants stay local to the issuing server.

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
| `crates/agent/src/groups/`, `crates/agent/src/group_work.rs`, `crates/agent/src/tools/group_chat.rs` | Group history, membership, inbox deliveries, linked work and bot actions |
| `crates/server/src/routes/groups.rs`, `crates/desktop/src/views/groups/` | Operator group API and desktop group conversations |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/agent_workspace_service.rs` | Bot workspace, offline manager, skill, and view mapping service |
| `crates/server/src/attention_service.rs` | Operator attention inbox aggregation service |
| `crates/server/src/routes/agents.rs` | Bot runtime, image generation, and management routes |
| `crates/server/src/routes/system.rs` | System summary, capabilities, MCP status, and attention inbox routes |
| `crates/server/src/routes/agent_loops.rs` | Recurring bot loop CRUD and run routes |
| `crates/server/src/routes/runs.rs` | Run, session, and UI background run admission/listing routes |
| `crates/desktop/src/views/chat/bot_form.rs`, `crates/desktop/src/views/chat/inspector.rs`, `crates/desktop/src/views/chat/avatar.rs`, `crates/desktop/src/views/routines` | Bot editor, avatars and moods, and recurring loops on Home |
