---
title: "Team"
description: "Teammates the operator defines, and how Main hands work to them."
---

A team is Main plus the bots the operator creates. A new install has Main alone.

<Info>**Status:** Built.</Info>

## How it works

```mermaid
flowchart LR
  Op["Operator"] -->|message| Main
  Main -->|"message_agent (async inbox)"| A["Teammate A"]
  Main -->|"message_agent"| B["Teammate B"]
  A <-->|"message_agent (auto-wake)"| B
  A -->|"reply / auto-wake"| Main
  B -->|"reply / auto-wake"| Main
  Main -->|"one answer"| Op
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

### Definitions and sessions

- **One set of definitions.** An Agent's instructions, Bot contract (`owns`, `anti_jobs`, `oversight`, `proof_requirements`), skills, tools and model preferences are stored as a file, defined once for the install and are not copied per task. A new home starts with Main alone: startup installs no teammate and the operator creates the team.
- **Opt-in starter catalog.** Five ready-to-install specialist templates (`scout`, `pocket-rex`, `forge`, `scribe`, `warden`) ship with concrete Bot contracts (`owns`, `anti_jobs`, `oversight`, `proof_requirements`, `temperament`, `tools`, `inbox_enabled: true`). They are never auto-installed on startup; the operator explicitly inspects and installs any template into the home, and duplicate IDs are refused.
- **Anti-generalist rule.** Split a teammate only when goal, tools, working style, oversight boundary or cadence differs; avoid vague "general helper" definitions without concrete `owns` and `proof_requirements`. New teammates default to `review` oversight and `inbox_enabled: true`.
- **Sessions are isolated.** Session identity, transcript, workspace, queue and authority are independent of the definition. Reusing an Agent never transfers another execution's context or permissions.
- **Only Main changes the team.** Of agents, only Main creates or changes a lasting definition, and only on an explicit operator request. Other sessions may read definitions.
- **A Space's teammates join the same team.** They carry their Space as owner (`space_owner`), are brought by the Space while it is on (never created, overwritten, or deleted by Main), and vanish cleanly when the Space is switched off without touching operator-created teammates.
- **A session is not a sandbox.** Security levels, the fence, tool scope and run cancellation apply to every session.

Why: per-task copies of agents drift and multiply. One definition per Agent with isolated sessions and an explicit Bot contract keeps role boundaries and verification clear without leaking context or authority between sessions. Keeping the starter catalog strictly opt-in preserves a minimal default home while still giving operators fast, well-scoped specialist templates.

### Live roster and recurring loops

- **Six working moods.** Every teammate surfaces a live [Working mood](/glossary#working-mood) (`idle`, `focused`, `researching`, `collaborating`, `waiting_approval`, `blocked`) along with its active task and pending inbox count, derived from `runtime_runs`, `agent_messages`, pending `input_requests`, and `auto_pause` health.
- **Recurring agent loops.** Operators can configure recurring schedules (an interval in seconds or a 5-field UTC cron expression) that dispatch prompts into a teammate's durable inbox when due or triggered manually. Loops respect `auto_pause`: when a teammate is auto-paused, scheduled and manual dispatches skip/refuse enqueueing new work until the operator resumes the teammate.

Why: live working moods let the operator tell at a glance whether a teammate is researching, collaborating, waiting on approval, or paused without digging through raw transcripts, while inbox-backed recurring loops reuse the same durable queueing, tracing, and auto-pause safety bounds as interactive assignments.

### Team messaging

- **One mechanism for all team coordination.** Main does simple work itself and hands focused work to teammates with `message_agent` (or `rushdino agent message` in `bash`, sharing the same domain store). There is no second synchronous delegation runtime.
- **Typed message contract.** A message carries `kind` (`request`, `handoff`, `question`, `deliverable`, `review_request`, `blocker`), optional `model_tier` (Main-only, default `fast`), `expected_proof`, `boundaries` (task-specific anti-jobs), `oversight_override` (tighten-only: `hand_over` -> `review` -> `approve`, never loosened), and `artifact_refs`.
- **Context and provenance propagation.** Every message carries `mission_id`, `root_chat_conversation_id` (so teammate shell approval cards appear in the operator's chat), `root_run_id`, `permission_policy`, and `permission_verified` (true only when originating from an authenticated operator turn or propagated from a verified message, enabling Auto Review safely across autonomous chains).
- **Auto-wake and reply routing.** Teammates default to `inbox_enabled: true` and wake automatically on pending messages. When a teammate finishes a message from Main or messages `main`, the dispatcher automatically wakes Main on the originating chat lane (using untrusted agent-turn framing so teammate text never forges operator authority or Pinned instructions) to verify proof and synthesize one answer. Replies between teammates wake the requesting teammate once per hop (never replying to a reply).
- **Loop and cycle bounds.** Self-messaging is refused. Two non-Main teammates may trade at most 4 new messages in 10 minutes (`pair_streak`), and a `mission_id` stops at `max_mission_hops` (12) to prevent runaway loops.
- **Queueing and isolation.** Inbox work queues per teammate and originating conversation. Work from different conversations runs side by side; messages from one conversation keep their order. Each teammate runs in its own workspace and cannot manage the team.

Why: a single asynchronous Actor Messaging model keeps Main's chat responsive while teammates collaborate autonomously across roles and Spaces, preserves durable SQLite state across restarts, routes approvals and verified task provenance cleanly without nested call-stack checkpoints, and prevents runaway agent loops.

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
| `crates/agent/src/agent_manager.rs` | Agent definitions and their workspaces |
| `crates/agent/src/agent_progress.rs` | Live working mood derivation and progress lanes |
| `crates/agent/src/starter_catalog.rs` | Opt-in anti-generalist starter team templates |
| `crates/agent/src/agent_loops.rs` | Recurring agent loop store, schedule parser, and dispatcher |
| `crates/agent/src/tools/message_agent.rs` | The `message_agent` tool |
| `crates/agent/src/agent_message_store.rs` | Durable mission and message store |
| `crates/agent/src/team_inbox.rs` | Team messaging rules and loop bounds |
| `crates/agent/src/inbox_dispatcher.rs` | Dispatch of queued inbox work, loop heartbeat, and Main wake-up |
| `crates/agent/src/sessions.rs` | Listing sessions and what a caller may see |
| `crates/server/src/routes/agents.rs` | Agent management and starter catalog routes |
| `crates/server/src/routes/agent_loops.rs` | Recurring agent loop CRUD and run routes |
| `crates/server/src/routes/background_runs.rs` | Starting and listing background runs for UI actions |
| `web/src/features/agents` | The team screen |
