---
title: "Bots & Peer Rules"
description: "Peer bots stored in SQLite, self-declared operating rules, and how Dino and bots collaborate."
---

RushDino uses a flat **Peer Bots** model: **Dino** (`main`) is seeded as the Primary Bot row (`id = "main"`) in the SQLite `bots` table, and every custom bot lives in the same table. Main uses the same minimal 2-layer prompt structure and persistent multi-turn context window as peer bots, is editable directly on Home (`/chat`), in Settings, or via `POST /api/agents`, and cannot be deleted. A fresh install starts with Dino alone—no specialist bots are pre-bundled.

<Info>**Status:** Built.</Info>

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
- **Same safety as any run.** It follows the install's shell security level and execution limits.

Why: UI actions in Main would block typed messages and mix machine-made prompts into the operator's conversation. Invisible sessions are rejected because the operator must see progress and failures. A background session reads untrusted content (a folder, a disk listing) with nobody watching; as Main it could manage RushDino or put words in the operator's chat, so its authority matches its read-only tool scope. Rejected: giving it the full agent tool set, since processes and inbox messages are writes no UI action needs.

### Definitions, rules, and sessions

- **Database-backed bot definitions.** Each bot's `display_name`, `description`, `system_prompt`, self-declared multi-line `rules`, Bot contract (`owns`, `anti_jobs`, `oversight`, `proof_requirements`), skills, tools, optional `profile_id`, `model`, reasoning `effort` (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `adaptive`), `color`, and customizable `avatar` (`shape`, `expression`, `color` stored in `bots.avatar_json`) live in the SQLite `bots` table—not in `.md`/`.toml` template files. Partial updates preserve omitted `description` values, and passing an empty string clears optional fields (`owns`, `anti_jobs`, `proof_requirements`, `profile_id`, `model`, `effort`), while `model_tier` continues to accept only `fast`, `balanced`, or `deep`. Model and effort are editable inline in the right-hand bot card on `/chat` or via `rushdino agent create`. A fresh home seeds `main` (`Dino`) alone; peer bots appear only when created.
- **Flexible creation & self-declared rules.** Creating a bot accepts natural names (generating an ID slug automatically when needed), optional description, multi-line `rules`, and permanent `temperament` (injected alongside contract fields into both `main` and peer bot prompts). Configured `bot.skills` are auto-loaded into peer bot inbox runs. Peer bots default to `model = "gpt-6.2-sol"`, `review` oversight, and `inbox_enabled: true`.
- **Peer coordination without admin elevation.** Bots collaborate directly in-process via `message_agent` (for peer requests and handoffs), `team_tasks` (shared Kanban board tasks and read-only `list_agents`/`get_agent` roster inspection), `list_spaces`, and any enabled Space's dynamic tool (`build_space`, `research_space`, `office_space`, `design_space`). Creating, updating, or deleting bot definitions (`POST /api/agents`, `DELETE /api/agents/:id`), assigning work directly from the UI (`POST /api/agents/:id/assign`), installing/removing skills, editing host settings, and managing credentials are **Operator-only** (Web UI or Operator HMAC CLI); `POST /api/agents/:id/handoff` is removed.
- **Shared multi-turn context & per-bot scoped memory.** Both `main` and peer bots retain persistent SQLite conversation history per lane (`Preserve` policy with rolling `cache_breakpoint` and `85% -> 40%` compaction), while session identity, workspace directory, queue, and authority remain isolated per bot. Each peer bot also keeps its own seat notes, versioned rows in SQLite (editable via `GET`/`PUT /api/agents/:id/memory`, undone via `POST /api/agents/:id/memory/undo`), injected into its inbox turns; see [Shared by the team](memory.md#shared-by-the-team).
- **A session is not a sandbox.** Security levels, the fence, tool scope, and run cancellation apply to every session.

Why: storing bots in SQLite eliminates drift between disk templates and runtime state, avoids legacy `.toml` defaults breaking inbox delivery, and lets bots follow Grok-Bot-style self-declared rules and peer collaboration while independent Safety/Security gates protect destructive and credential boundaries.

### Live roster and recurring loops

- **Six working moods.** Every bot surfaces a live [Working mood](/glossary#organisation) (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) along with its active task, `pending_inbox_count`, `pending_approval_count`, `last_completed_at`, and `auto_pause` health, derived from tracked `runtime_runs` (covering both `main`'s `desktop`/session runs and tracked peer inbox runs with live tool events), `agent_messages`, and pending `input_requests`.
- **Recurring agent loops.** Operators can configure recurring schedules (an interval in seconds or a 5-field cron expression in `"UTC"` or `"local"` timezone, plus optional `quiet_if_empty`) on Dino (`main`) or any peer bot. Local schedules advance strictly past the current timestamp across DST transitions. Schedules dispatch prompts into the bot's durable inbox when due or triggered manually, record durable `agent_loop_runs` history (`GET /api/agent-loops/:id/runs`), and synchronize completion/`quiet` (suppressing noisy deliverables, history writes, and task logs on `[NO_UPDATE]` or empty replies for both Dino and peer bots)/failure outcomes back from `InboxDispatcher`. Non-quiet peer routine deliverables route to `"operator"`, and `main` loops honor `model_tier` and propagate failures without being deadlocked by `auto_pause`. Peer loops still respect `auto_pause` and optional spend budgets (`skipped_paused`, `skipped_budget`).
- **Unified Attention List & Daily activity log.** `GET /api/attention` aggregates actionable items across pending approvals/questions, auto-paused bots, active blockers/review requests/questions, failed routines, and spend budget alerts. `GET /api/team-activity` supports filtering by specific calendar `date` (`YYYY-MM-DD`, with optional `until`), `kind`, `missionId`, `agent`, and `state` so operators can inspect any day's bot activity.

Why: live working moods let the operator tell at a glance whether a bot is researching, collaborating, waiting on approval, or paused without digging through raw transcripts, while inbox-backed recurring loops reuse the same durable queueing, tracing, and auto-pause safety bounds as interactive assignments.

### Peer messaging

- **One mechanism for all bot coordination.** Dino and peer bots coordinate work and handoffs exclusively in-process through `message_agent` (and shared `/board` cards via `team_tasks`); `POST /api/agents/:id/assign` remains strictly for operator Web UI / CLI direct messages to a bot, and `POST /api/agents/:id/handoff` is removed.
- **Typed message contract.** A message carries `kind` (`request`, `handoff`, `question`, `deliverable`, `review_request`, `blocker`), `expected_proof`, `boundaries` (task-specific anti-jobs), `oversight_override` (tighten-only: `hand_over` -> `review` -> `approve`, never loosened), and `artifact_refs`.
- **Context and provenance propagation.** Every message carries `mission_id`, `root_chat_conversation_id` (so shell approval cards appear in the operator's chat), `root_run_id`, `permission_policy`, and `permission_verified` (true only when originating from an authenticated operator turn or propagated from a verified message, enabling Auto Review safely across autonomous chains).
- **Auto-wake and reply routing.** Bots default to `inbox_enabled: true` and wake automatically on pending messages. When a bot finishes a message from Dino or messages `main`, the dispatcher automatically wakes Dino on the originating chat lane (using untrusted agent-turn framing so peer bot text never forges operator authority or Pinned instructions) to verify proof and synthesize one answer. Replies between bots wake the requesting bot once per hop (never replying to a reply). When a peer bot's inbox run fails on a transient provider/network error, the server retries it once with backoff; if a teammate task still fails, the server posts a `blocker` message to `main`'s inbox (bounded by `max_mission_hops`) to automatically wake Dino on the originating chat lane so Dino can recover, reassign, or update the operator.
- **Loop and cycle bounds.** Self-messaging is refused. Two non-Main bots may trade at most 4 new messages in 10 minutes (`pair_streak`), and a `mission_id` stops at `max_mission_hops` (12) to prevent runaway loops.
- **Restart, reload, and bot deletion reconciliation.** Any `processing` inbox message interrupted by a server restart or background-worker stop/reload is reconciled to `failed` (never blindly replayed so tool side effects do not repeat), syncing linked recurring loop runs (`failed`) and Kanban tasks (`blocked`) without incrementing `auto_pause` or waking `main`. Deleting a bot fails any undelivered (`pending` or `processing`) inbox messages addressed to it, and senders do not remain in `collaborating` for messages queued to an auto-paused recipient.
- **Queueing and isolation.** Inbox work queues per bot and originating conversation. Work from different conversations runs side by side; messages from one conversation keep their order. Each bot runs in its own workspace folder.

### One answer

- **One answer.** Main turns teammate results into one operator-facing answer instead of forwarding or concatenating reports.
- **Evidence stays.** Raw replies remain in the teammates' sessions, inbox history and traces; the full original is shown only when the operator asks.
- **Background sessions deliver their own result** and are not synthesized by Main.

Why: forwarded reports read as several voices and bury the answer. Work that went through Main comes back as one answer while the evidence stays traceable.

## Related

<CardGroup cols={2}>
  <Card title="Teammate model tiers" icon="microchip" href="/features/models#teammate-model-tiers">The model tier a teammate runs on.</Card>
  <Card title="Safety" icon="shield-halved" href="/features/safety">The security level and fence every session follows.</Card>
  <Card title="Chat" icon="comments" href="/features/chat">The conversation team work reports back to.</Card>
  <Card title="Glossary" icon="book" href="/glossary">Agent, Mission, Background session and the other terms used here.</Card>
</CardGroup>

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/20261125020000_bots_table.sql` | SQLite `bots` table schema |
| `crates/agent/src/agent_manager/` | DB-backed bot definitions and workspace isolation |
| `crates/agent/src/agent_progress/` | Live working mood derivation and progress lanes |
| `crates/agent/src/agent_loops/` | Recurring agent loop store, schedule parser, and dispatcher |
| `crates/agent/src/tools/message_agent.rs` | The `message_agent` tool |
| `crates/agent/src/agent_message_store/` | Durable mission and message store |
| `crates/agent/src/team_inbox.rs` | Peer messaging rules and loop bounds |
| `crates/agent/src/inbox_dispatcher/` | Dispatch of queued inbox work, loop heartbeat, and Main wake-up |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/agent_workspace_service.rs` | Bot workspace, offline manager, skill, and view mapping service |
| `crates/server/src/attention_service.rs` | Operator attention inbox aggregation service |
| `crates/server/src/routes/agents.rs` | Bot runtime and management routes |
| `crates/server/src/routes/attention.rs` | Attention inbox routes |
| `crates/server/src/routes/agent_loops.rs` | Recurring bot loop CRUD and run routes |
| `crates/server/src/routes/background_runs.rs` | Starting and listing background runs for UI actions |
| `web/src/features/agents` | Bot editor modal, avatars, moods, and recurring loops used inline on Home |
| `web/src/components/attention/AttentionDialog.tsx`, `web/src/lib/attentionApi.ts` | Unified Attention List dialog and client API |
