---
title: "Bots & Peer Rules"
description: "Peer bots stored in SQLite, self-declared operating rules, and how Dino and bots collaborate."
---

RushDino uses a flat **Peer Bots** model: **Dino** (`main`) is seeded as the Primary Bot row (`id = "main"`) in the SQLite `bots` table, and every custom bot lives in the same table. Main uses the same minimal 2-layer prompt structure and persistent multi-turn context window as peer bots, is editable directly on Home (`/chat`), in Settings, or via `POST /api/agents`, and cannot be deleted. A fresh install starts with Dino alone—no specialist bots are pre-bundled.

<Info>**Status:** Built — includes peer bots, recurring loops, event triggers, and silent sleep-time Dreaming.</Info>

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
- **Never Main, and read-only.** A background session holds only `bash` and `read` with no in-process backend or Space tools and no HTTP credentials; it cannot reach Main-only operations, lists and opens no session or run (its own included), and cannot send team messages.
- **Same safety as any run.** It follows the runtime guardrails and execution limits.

Why: UI actions in Main would block typed messages and mix machine-made prompts into the operator's conversation. Invisible sessions are rejected because the operator must see progress and failures. A background session reads untrusted content (a folder, a disk listing) with nobody watching; as Main it could manage RushDino or put words in the operator's chat, so its authority matches its read-only tool scope. Rejected: giving it the full agent tool set, since processes and inbox messages are writes no UI action needs.

### Definitions, rules, and sessions

- **Database-backed bot definitions.** Each bot's `display_name`, `description`, `system_prompt`, self-manageable multi-line `rules`, `skills`, `tools`, optional `profile_id`, `model`, reasoning `effort` (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `adaptive`), `color`, customizable `avatar` (`shape`, `expression`, `color` stored in `bots.avatar_json`), and optional Space association (`space_id`, `is_space_lead`) live in the SQLite `bots` table—not in `.md`/`.toml` template files. Partial updates preserve omitted `description` values, and passing an empty string clears optional fields (`profile_id`, `model`, `effort`, `space_id`, `tools`), while `model_tier` continues to accept only `fast`, `balanced`, or `deep`. Model and effort are editable inline in the right-hand bot card on `/chat`, by Main via `team_tasks`, or via the Operator CLI. A fresh home seeds `main` (`Dino`) alone; custom peer bots appear when created, and installing a [Space](spaces.md#default-bots-space-lead-skills-and-screens) seeds its bundled `[[bots]]` starter team into SQLite `bots` once as ordinary editable bots (and prompts render `[Space Lead: <space>]` / `[Space: <space>]` in `## Peer Bots`).
- **Full autonomy & bot self-management.** Runtime guardrails, protected credentials, mission-folder pinning, and tool scopes define the environment boundary; inside that boundary, every bot runs with full autonomy without per-bot `Oversight` gates (`hand_over`, `review`, `approve`) or operator-authored `Contract` boilerplate (`owns`, `anti_jobs`, `proof_requirements`). Bots manage their own working rules and seat notes through `memory` (`read_self`, `update_self_notes`, `update_self_rules`), backed by versioned SQLite storage. Configured `bot.skills` are auto-loaded into peer bot runs, and new peer bots get the connected provider's default model at creation and `inbox_enabled: true`.
- **Same operating mechanism; Main differs only in primary role.** Both `main` and peer bots render through the same flat deterministic system prompt builder (`system_prompt.rs` including `## Rules`, `## Self Notes`, `## Peer Bots`, and skill discovery), receive direct operator messages without inter-agent inbox wrappers, compute passive `recall_hint` pointers, retain persistent SQLite multi-turn history (`Preserve` policy with rolling `cache_breakpoint` and `85% -> 40%` compaction), record `UsageMetricsStore` telemetry, and share the exact same built-in, Space, and MCP tool set (including `send_user` scoped to the bot's own active conversation). Main (`Dino`) differs only in its role as the operator's primary conversation partner (`/chat`, "One answer" synthesis, and blocker wake-ups) and general sessions. Each bot runs in its own workspace folder, and finished bot tasks on `/board` transition directly to `Done`.
- **Peer coordination and Main bot definitions.** Bots collaborate directly in-process via `message_agent` (for peer requests and handoffs), `team_tasks` (shared Kanban board tasks and read-only `list_agents`/`get_agent` roster inspection), `list_spaces`, and any enabled Space's dynamic tool (`build_space`, `research_space`, `office_space`, `design_space`). Main in an operator conversation (`Turn::Main`, excluding external-channel turns and read-only background turns) may create and update bot definitions (`display_name`, `description`, `system_prompt`, `rules`, `skills`, `tools`, `icon`, `color`, `avatar`, `claim_tags`, `inbox_enabled`, `model_tier`, `profile_id`, `model`, `effort`) in-process via `team_tasks` (`create_agent`, `update_agent`), while preserving existing Space ownership (`space_id`, `is_space_lead`) and refusing overwrites of Space-owned bots. Deleting bots (`DELETE /api/agents/:id`), assigning work directly from the UI (`POST /api/agents/:id/assign`), installing/removing skills, editing host `config.toml`, managing credentials, and running `rushdino` admin CLI commands stay strictly **Operator-only** (Desktop app or Operator terminal CLI); `POST /api/agents/:id/handoff` is removed.
- **A session is not a sandbox.** Runtime guardrails, tool scope, and run cancellation apply to every session.

Why: storing bots in SQLite eliminates drift between disk templates and runtime state, avoids legacy `.toml` defaults breaking inbox delivery, and lets every bot share one self-managing autonomous runtime inside the host Security boundary.

### Live roster and recurring loops

- **Six working moods.** Every bot surfaces a live [Working mood](/glossary#organisation) (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) along with its active task, its current `activity` while a run is working (`reading` for read, search and fetch tools, `writing` for file writes and edits, `running` for shell commands, `talking` for messages to other bots, `thinking` otherwise), `pending_inbox_count`, pending user question count (`pending_approval_count` from `input_requests`, counted for the bot whose run asked, even when the question shows in Dino's chat), `last_completed_at`, its `last_outcome` (`success` or `failed`, from its latest finished run) with `last_outcome_at`, and `auto_pause` health, derived from tracked `runtime_runs` (covering both `main`'s `desktop`/session runs and tracked peer inbox runs with live tool events), `agent_messages`, and pending `input_requests`.
- **Recurring agent loops.** Operators can configure recurring schedules (an interval in seconds or a 5-field cron expression in `"UTC"` or `"local"` timezone, plus optional `quiet_if_empty`) on Dino (`main`) or any peer bot, and bots can manage routines in-process via `routines` (Main in non-channel, non-background operator turns manages routines across the team, peer bots manage only their own routines, and external-channel or read-only background turns cannot create, update, or delete routines). Local schedules advance strictly past the current timestamp across DST transitions. Schedules dispatch prompts into the bot's durable inbox when due or triggered manually, record durable `agent_loop_runs` history (`GET /api/agent-loops/:id/runs`), and synchronize completion/`quiet` (suppressing noisy deliverables, history writes, and task logs on `[NO_UPDATE]` or empty replies for both Dino and peer bots)/failure outcomes back from `InboxDispatcher`. Non-quiet peer routine deliverables route to `"operator"`, and `main` loops honor `model_tier` and propagate failures without being deadlocked by `auto_pause`. Peer loops still respect `auto_pause` and optional spend budgets (`skipped_paused`, `skipped_budget`).
- **Unified Attention List & Daily activity log.** `GET /api/attention` aggregates actionable items across pending questions (`questions` and `botId`/`byBot`), auto-paused bots, active blockers/review requests/questions, failed routines, and spend budget alerts. `GET /api/team-activity` supports filtering by specific calendar `date` (`YYYY-MM-DD`, with optional `until`), `kind`, `missionId`, `agent`, and `state` so operators can inspect any day's bot activity.

Why: live working moods let the operator tell at a glance whether a bot is researching, collaborating, waiting on a question, or paused without digging through raw transcripts, while inbox-backed recurring loops reuse the same durable queueing, tracing, and auto-pause safety bounds as interactive assignments.

### Sleep, wake, and event triggers

- **Asleep by default, awake on trigger.** A bot with no active run and no pending inbox work stays asleep (`idle`) with zero background turns or polling; its definition and multi-turn history stay durable in SQLite until a trigger wakes it.
- **Event triggers.** Alongside operator messages, peer `message_agent` deliveries, external channels, and opt-in recurring loops, operator-configured event triggers normalize external or local events into bounded inbox dispatches with explicit trust framing (`external` vs `operator`), event filtering, deduplication keys, per-trigger cooldowns, spend-budget gating, and isolated conversation lanes—waking only the addressed bot when an event is actionable. Triggers are API-only (`/api/event-triggers`): the app has no screen for them, because waking bots must not need manual setup. External trigger lanes are excluded from Dreaming's operator feedback extraction so untrusted payloads never become Guidance.
- **Background processes wake Dino by themselves.** When a background process Dino started ends on its own (exit, or a signal from outside) after the turn that started it, and no read (get, logs, wait) has shown Dino the end, the system queues one `process_ended` inbox wake from `system:process` into the chat the process came from, carrying the exit status and last output lines framed as data. Stops someone chose, timeouts, resets, shutdowns, operator processes, and teammates' processes (which stop with the teammate's turn) wake no one.
- **New bots greet the operator first.** When a peer bot is created (in the app, through the API, or by Main with `team_tasks`), the system queues one `greeting` inbox wake from `system:greeting`, and the bot writes its own short self-introduction, which reaches the operator in its chat. Bots that already existed, Main, a Space's starter team, bots with their inbox off, and creations that pass `greet: false` are not greeted. Chats never show the `system:` wake itself, only the bot's answer.
- **Silent upgrades while sleeping.** Background maintenance—Dreaming, idle context compaction, and idle-gated Guidance or approved skill commits—updates a sleeping bot's durable Brain state without waking the bot or appending synthetic messages to its chat. On its next real trigger, the bot wakes directly into its refreshed prompt.

Why: event-driven wake avoids polling waste and reaction latency, while silent sleep-time upgrades let bots improve continuously without interrupting ongoing conversations or burning extra wake-up turns.

### Peer messaging

- **One mechanism for all bot coordination.** Dino and peer bots coordinate work and handoffs exclusively in-process through `message_agent` (and shared `/board` cards via `team_tasks`); `POST /api/agents/:id/assign` remains strictly for operator desktop app / CLI direct messages to a bot, and `POST /api/agents/:id/handoff` is removed.
- **Typed message contract.** A message carries `kind` (`request`, `handoff`, `question`, `deliverable`, `review_request`, `blocker`), `expected_proof`, `boundaries`, and `artifact_refs`. Every bot runs autonomously without `oversight_override` gating.
- **Context and provenance propagation.** Every message carries `mission_id`, `root_chat_conversation_id`, and `root_run_id`.
- **Auto-wake and reply routing.** Bots default to `inbox_enabled: true` and wake automatically on pending messages. When a bot finishes a message from Dino or messages `main`, the dispatcher automatically wakes Dino on the originating chat lane (using untrusted agent-turn framing so peer bot text never forges operator authority or Pinned instructions) to verify proof and synthesize one answer. Replies between bots wake the requesting bot once per hop (never replying to a reply). When a peer bot's inbox run fails on a transient provider/network error, the server retries it once with backoff; if a teammate task still fails, the server posts a `blocker` message to `main`'s inbox (bounded by `max_mission_hops`) to automatically wake Dino on the originating chat lane so Dino can recover, reassign, or update the operator. An operator abort of a teammate run (or of any run above it) is not a failure: the message is marked `failed` with "cancelled by the operator", its Kanban task is `blocked`, and no blocker, Main wake-up, or `auto_pause` count follows.
- **Channel turns.** A message from an outside chat reaches the bot chosen to answer it as an inbox message from `channel:<id>` with a server-built channel card, on a lane of its own per channel, and its final answer goes back into that chat; see [Channels](channels.md).
- **Loop and cycle bounds.** Self-messaging is refused. Two bots may trade at most 4 new messages in 10 minutes (`pair_streak`); Main counts too when a teammate's message woke it, and is exempt only in a turn the operator started. Parallel `message_agent` calls in one response are checked one at a time, so they cannot pass the streak together. A `mission_id` stops at `max_mission_hops` (12) or at 36 team messages, whichever comes first, to prevent runaway loops.
- **Restart, reload, and bot deletion reconciliation.** Any `processing` inbox message interrupted by a server restart or background-worker stop/reload is reconciled to `failed` (never blindly replayed so tool side effects do not repeat), syncing linked recurring loop runs (`failed`) and Kanban tasks (`blocked`) without incrementing `auto_pause`. For an interrupted teammate task, the server queues a `blocker` to `main` (same bounds as a failed task) so Dino checks what was already done and resumes, reassigns, or simplifies the work, and the operator still gets a final result. Deleting a bot fails any undelivered (`pending` or `processing`) inbox messages addressed to it, senders do not remain in `collaborating` for messages queued to an auto-paused recipient or to one waiting on the operator's answer, nor for a `blocker` they sent, and a bot's own reply (a message with `reply_to_message_id`) never keeps it `collaborating` while the recipient has yet to read it.
- **Queueing and isolation.** Inbox work queues per bot and originating conversation. Work from different conversations runs side by side; messages from one conversation keep their order. Each bot runs in its own workspace folder.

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
| `crates/common/migrations/` | SQLite `bots` table schema and the seeded `main` row |
| `crates/agent/src/agent_manager/` | DB-backed bot definitions and workspace isolation |
| `crates/agent/src/agent_progress/` | Live working mood derivation and progress lanes |
| `crates/agent/src/agent_loops/` | Recurring agent loop store, schedule parser, and dispatcher |
| `crates/agent/src/tools/message_agent.rs` | The `message_agent` tool |
| `crates/agent/src/agent_message_store/` | Durable mission and message store |
| `crates/agent/src/team_inbox.rs` | Peer messaging rules and loop bounds |
| `crates/agent/src/inbox_dispatcher/` | Dispatch of queued inbox work, loop heartbeat, and Main wake-up |
| `crates/agent/src/process_wake.rs` | Waking Dino when its background process ends unseen |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/agent_workspace_service.rs` | Bot workspace, offline manager, skill, and view mapping service |
| `crates/server/src/attention_service.rs` | Operator attention inbox aggregation service |
| `crates/server/src/routes/agents.rs` | Bot runtime, image generation, and management routes |
| `crates/server/src/routes/system.rs` | System summary, capabilities, MCP status, and attention inbox routes |
| `crates/server/src/routes/agent_loops.rs` | Recurring bot loop CRUD and run routes |
| `crates/server/src/routes/runs.rs` | Run, session, and UI background run admission/listing routes |
| `crates/desktop/src/views/chat/bot_form.rs`, `crates/desktop/src/views/chat/inspector.rs`, `crates/desktop/src/views/chat/avatar.rs`, `crates/desktop/src/views/routines` | Bot editor, avatars and moods, and recurring loops on Home |
