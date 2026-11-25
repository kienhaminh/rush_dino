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
  Main <-->|"message_agent / assign (async inbox)"| A["Bot A"]
  Main <-->|"message_agent / assign"| B["Bot B"]
  A <-->|"message_agent / handoff (auto-wake)"| B
  UI["UI action"] --> BG["Background session (read-only)"]
```

## Rules

### Background sessions

- **A UI action gets its own session.** It never touches Main's draft, selection, transcript or queue.
- **Readable, not writable.** The operator sees the session's state, result and failure, and cannot write to it; it takes no follow-up message. Its result is delivered once, to the session.
- **The kind of action fixes the tools.** A request names a known kind, and each kind declares a short tool list. A session without a kind has no tools.
- **Never Main, and read-only.** A background session's shell and the processes it starts cannot call Main routes or any agent route that changes something; they reach reading routes only. It lists and opens no session or run, its own included. It cannot send team messages.
- **Same safety as any run.** It follows the install's shell security level and execution limits.

Why: UI actions in Main would block typed messages and mix machine-made prompts into the operator's conversation. Invisible sessions are rejected because the operator must see progress and failures. A background session reads untrusted content (a folder, a disk listing) with nobody watching; as Main it could manage RushDino or put words in the operator's chat, so its authority matches its read-only tool scope. Rejected: giving it the whole agent tier, since processes and inbox messages are writes no UI action needs.

### Definitions, rules, and sessions

- **Database-backed bot definitions.** Each bot's `display_name`, `description`, `system_prompt`, self-declared multi-line `rules`, Bot contract (`owns`, `anti_jobs`, `oversight`, `proof_requirements`), skills, tools, and model preferences live in the SQLite `bots` table—not in `.md`/`.toml` template files. A fresh home seeds `main` (`Dino`) alone; peer bots appear only when created.
- **Flexible creation & self-declared rules.** Creating a bot accepts natural names (generating an ID slug automatically when needed), optional description, and multi-line `rules`. Peer bots default to `model = "gpt-6.2-sol"`, `review` oversight, and `inbox_enabled: true`.
- **Peer coordination & rule sharing.** Bots operate as peers rather than locked subordinates: any active bot can create or update bots and rules (`POST /api/agents`), assign or hand off work (`POST /api/agents/:id/assign`, `POST /api/agents/:id/handoff`, `message_agent`), and read Space metadata (`GET /api/spaces`). Deleting bot definitions (`DELETE /api/agents/:id`, always blocked for `main`), credentials, and the host Security level remain protected (`Main` / operator-only) so peer bots cannot accidentally delete definitions or loosen system-wide security.
- **Shared multi-turn context architecture.** Both `main` and peer bots retain persistent SQLite conversation history per lane (`Preserve` policy with rolling `cache_breakpoint` and `85% -> 40%` compaction), while session identity, workspace directory, queue, and authority remain isolated per bot.
- **A session is not a sandbox.** Security levels, the fence, tool scope, and run cancellation apply to every session.

Why: storing bots in SQLite eliminates drift between disk templates and runtime state, avoids legacy `.toml` defaults breaking inbox delivery, and lets bots follow Grok-Bot-style self-declared rules and peer collaboration while independent Safety/Security gates protect destructive and credential boundaries.

### Live roster and recurring loops

- **Six working moods.** Every bot surfaces a live [Working mood](/glossary#working-mood) (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) along with its active task and pending inbox count, derived from `runtime_runs`, `agent_messages`, pending `input_requests`, and `auto_pause` health.
- **Recurring agent loops.** Operators can configure recurring schedules (an interval in seconds or a 5-field UTC cron expression) that dispatch prompts into a bot's durable inbox when due or triggered manually. Loops respect `auto_pause`: when a bot is auto-paused, scheduled and manual dispatches skip/refuse enqueueing new work until resumed.

Why: live working moods let the operator tell at a glance whether a bot is researching, collaborating, waiting on approval, or paused without digging through raw transcripts, while inbox-backed recurring loops reuse the same durable queueing, tracing, and auto-pause safety bounds as interactive assignments.

### Peer messaging

- **One mechanism for all bot coordination.** Dino does simple work directly and hands focused work to bots with `message_agent` (and `rushdino agent assign` / `handoff` from the CLI, sharing the same durable inbox). Peer bots use the exact same `message_agent` and `/api/agents/:id/assign` / `/handoff` paths with one another.
- **Typed message contract.** A message carries `kind` (`request`, `handoff`, `question`, `deliverable`, `review_request`, `blocker`), optional `model_tier` (`fast`, `balanced`, `deep`), `expected_proof`, `boundaries` (task-specific anti-jobs), `oversight_override` (tighten-only: `hand_over` -> `review` -> `approve`, never loosened), and `artifact_refs`.
- **Context and provenance propagation.** Every message carries `mission_id`, `root_chat_conversation_id` (so shell approval cards appear in the operator's chat), `root_run_id`, `permission_policy`, and `permission_verified` (true only when originating from an authenticated operator turn or propagated from a verified message, enabling Auto Review safely across autonomous chains).
- **Auto-wake and reply routing.** Bots default to `inbox_enabled: true` and wake automatically on pending messages. When a bot finishes a message from Dino or messages `main`, the dispatcher automatically wakes Dino on the originating chat lane (using untrusted agent-turn framing so peer bot text never forges operator authority or Pinned instructions) to verify proof and synthesize one answer. Replies between bots wake the requesting bot once per hop (never replying to a reply).
- **Loop and cycle bounds.** Self-messaging is refused. Two non-Main bots may trade at most 4 new messages in 10 minutes (`pair_streak`), and a `mission_id` stops at `max_mission_hops` (12) to prevent runaway loops.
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
  <Card title="Glossary" icon="book" href="/glossary">Agent, Teammate, Mission, Background session and the other terms used here.</Card>
</CardGroup>

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/20261125020000_bots_table.sql` | SQLite `bots` table schema |
| `crates/agent/src/agent_manager.rs` | DB-backed bot definitions and workspace isolation |
| `crates/agent/src/agent_progress.rs` | Live working mood derivation and progress lanes |
| `crates/agent/src/agent_loops.rs` | Recurring agent loop store, schedule parser, and dispatcher |
| `crates/agent/src/tools/message_agent.rs` | The `message_agent` tool |
| `crates/agent/src/agent_message_store.rs` | Durable mission and message store |
| `crates/agent/src/team_inbox.rs` | Peer messaging rules and loop bounds |
| `crates/agent/src/inbox_dispatcher.rs` | Dispatch of queued inbox work, loop heartbeat, and Main wake-up |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/routes/agents.rs` | Bot runtime and management routes |
| `crates/server/src/routes/agent_loops.rs` | Recurring bot loop CRUD and run routes |
| `crates/server/src/routes/background_runs.rs` | Starting and listing background runs for UI actions |
| `web/src/features/agents` | Bot editor modal, avatars, moods, and recurring loops used inline on Home |
