---
title: "Chat"
description: "One conversation with Main, steered while it runs."
---

The operator works with RushDino through one conversation with Main. Main answers itself or delegates, and every answer comes back in Main's voice.

<Info>**Status:** Built. The chat list renders every message; windowing it is on the [tech debt](../tech-debt.md) list.</Info>

## Rules

### One conversation

- Main can accept a Board follow-up in a private operator conversation. A scheduled check runs separately from foreground chat. The result reaches the originating chat only when the requested condition is satisfied. An explicit pause, cancellation or change of time invalidates the older check. Chat-created routines also remember their destination. Quiet routine runs retain a receipt without inserting their prompt, progress or empty result into the user chat. Run history includes the execution and trace IDs when available. It shows token counts when the provider reported them for every successful model call and the totals agree. While a quiet run is deciding whether to report, its tools cannot send to users, teammates or channels, ask for input, dispatch Board work or start a background process. Normal Board edits remain available. A routine that needs explicit outbound actions can run with quiet mode off.

- **Main plus deliberately opened general sessions.** The operator types in one Main conversation; what the operator sees there is those requests and their results. The operator can open a separate general session through the API (`POST /api/conversations` with source `session`). Main may start a turn in it with `rushdino run start --conversation-id`, and only Main among agents lists or opens it. No app screen opens one yet. Paired Telegram DMs accept new messages from Telegram. Other historical user conversations are read-only.
- **Agent transcripts are execution state,** not conversations the operator joins.
- **A message sent while Main is busy steers that run.** It is delivered in order at the next safe tool-round boundary. The runtime neither aborts and restarts the turn nor queues another one; completed tool effects and delivered replies stay, and a run cannot finish while an accepted steering message is unread.
- **Steering is durable or refused.** An accepted message is stored and visible as a user message; a closed run refuses it. Retrying the same message is idempotent, and a refused one is never silently turned into new work.
- **Steering changes only the instructions.** Only the operator steers. The run keeps its model, skills and permission scope, and a steering message does not answer a pending question.
- **Stop is run cancellation through the API.** It cancels the in-flight model request without waiting for a reply, and no completion reply is published afterwards. The app has no Stop control.
- **Context keeps tool rounds whole.** Main's model context pairs each completed tool call with its result and withholds an incomplete round; the stored transcript stays complete.
- **Server-owned recovery and wake-up.** When a Main run stops on a recoverable runtime failure (transient provider/network error, iteration limit, loop stall, or unexpected worker failure) and `agent.auto_recovery` is enabled (the default), the failed run remains recorded as `failed`, and the server handles recovery itself: it wakes Main in one bounded recovery run on the same conversation lane (with an ephemeral internal recovery brief, never a fake user bubble) so Main can pivot safely or proactively tell the operator what happened and what it needs. Aborted runs, spend-budget halts, and security/validation/auth refusals are never auto-retried, and a recovery run never chains another recovery. The server does not inject synthetic error banners or fallback notices into chat; run and command failures stay in Traces, and the agent itself sends a normal chat message whenever the operator needs to know.
- **Direct peer conversations and Spaces.** Home lets the operator chat directly with Dino (`main`) or any peer bot; Main remains the default primary conversation. Each opened file of a [Space](spaces.md) has its own team chat with Main rather than a separate bot identity.
- **Home and a paired Telegram DM share context.** When the operator switches channels, the same bot sees recent questions and answers from the other channel and can look up older exchanges with `memory`. Each message and reply stays in the transcript where it was sent. This applies to Main and to direct chats with teammates. See [Telegram accounts](channels.md#accounts).

Why: the operator needs one place that is always there to start from. A correction should change ongoing work rather than wait behind the answer it corrects; aborting and restarting the turn could repeat completed effects. General sessions keep separate work, such as CLI runs and evaluation trials, out of Main's transcript while Home allows talking directly to any teammate when desired.

### Group conversations

Open **Groups** in the sidebar to talk to several bots in one place. The group transcript contains shared posts and replies. Each direct chat keeps its own history. A message can show pending, processing, completed or failed delivery for each recipient. See [group chats](team.md#group-chats) for mention routing and limits.

### When agents ask

- **Routine tools run autonomously.** Browser consent and a one-time request to run outside the macOS shell guard follow the [safety rules](safety.md#runtime-guardrails).
- **A question only when the answer changes the work.** An agent asks through a question or form card while the run waits. Progress messages never ask and never capture an answer. A teammate working for the operator's chat asks in that chat, and its request names the asking bot (`agentId`). If a request fails before an answer arrives, the run records it as cancelled.
- **A secret is never typed into chat,** because the value would reach the model. Credentials are entered in Settings.

Why: approving every tool call makes the operator an inbox. Runtime guardrails protect credentials, mission folders, and runtime state instead, and agents stay bounded by tool scope, cancellation, and execution limits.

### Display feed

- **The request determines the reply format.** Desktop supports Markdown. A simple answer can stand alone. Longer work can use `update_plan` to show a meaningful current milestone without posting the full plan.

- **A bounded display feed, not the transcript.** Main chat reads a bounded snapshot of the newest messages and then deltas. Older messages load as pages, and a failed page keeps the transcript and can be retried. The feed synchronizes current display state, not every intermediate transition.
- **Notices over a stream, state over HTTP.** A server-sent stream only says that a conversation changed; it carries no transcript and no recovery cursor. HTTP owns chat admission, steering, question answers, and the snapshot and delta reads. A client reconciles from its last applied delta, so a dropped or reconnected stream loses nothing, and it falls back to polling when the stream fails.
- **The cursor is opaque and scoped.** It is signed and bound to the operator, the conversation, its reset generation and the server instance. An expired, foreign, reset or restarted cursor is answered with a resync, which replaces the display with a fresh bounded snapshot; a conversation the caller cannot access stays not found.
- **One consistent read.** Messages, run state, traces, metrics and pending questions in one response come from one read; a concurrent change retries it. Identity, never text, deduplicates bubbles, and a live change wins over an overlapping history page.
- **No WebSocket and no token stream.** Chat has no WebSocket; only dictation has one. A run consumes whole model replies, and nothing reaches the operator except `send_user` messages and run completion. Each `send_user` message is its own bubble and appears while the run continues.
- **Bounded on the server.** Streams share a concurrency limit and release it on disconnect, and retained change history is bounded; a client too far behind resyncs.

Why: reading the whole transcript on every change grows with the conversation, and a stream that carried the transcript would make recovery depend on every event arriving. A notice plus an idempotent read keeps one source of truth and makes reconnect trivial.

Related: [Harness](tools-and-commands.md#harness), [Workspace](desktop-app.md#workspace), [Fast local chat](../architecture.md#fast-local-chat).

### Context Hub attachments

Desktop file attachments belong to the conversation where they were sent. The server stores immutable byte pieces and their metadata in SQLite. The scoped revision ID incorporates the conversation, filename and content digest. A changed file with the same name gets a new ID. Completed sources survive server restarts. An unfinished upload expires after 24 hours of inactivity when a later upload starts.

The bot reads a revision with `context_source`. It returns bounded byte ranges as UTF-8 or base64, the SHA-256 checksum, a link and the next byte offset. Direct reads check the conversation. Delegated reads check the server's root chat and run. A channel bot can read an explicitly granted revision while processing a message in its assigned channel. Revoking the grant or removing its seat ends that access. Background turns have no attachment access. The run associates successful reads with its final answer, including answers delivered with `send_user`. The saved result links to the original as `rushdino://source/<revision-id>`.

## Code

| Path | Holds |
| --- | --- |
| `crates/server/src/routes/chat.rs` | HTTP admission of a chat turn |
| `crates/server/src/routes/conversations.rs` | Conversation reads, the display feed and its stream |
| `crates/server/src/routes/runs.rs`, `crates/server/src/routes/input_requests.rs` | Run lifecycle (`404 NotFound` on unknown run IDs) and pending question answers |
| `crates/agent/src/conversation/` | The conversation domain |
| `crates/agent/src/steering.rs` | Steering requests for the active Main run |
| `crates/agent/src/conversation_updates.rs` | Bounded display reads and invalidations behind the feed |
| `crates/agent/src/react_loop.rs` | The model and tool loop of a run |
| `crates/agent/src/engine/assistant_runs/` | Assistant run admission, preparation, and execution |
| `crates/agent/src/run_recovery.rs` | Server-owned run failure classification, recovery prompts and bounded wake-up rules |
| `crates/agent/src/tools/request_user_input.rs` | Question and form cards |
| `crates/desktop/src/views/chat` | The chat screen: the bot roster the app sidebar shows, the New bot editor, transcript, cards and the Bot Info panel |
| `crates/desktop/src/client/feed.rs`, `crates/desktop/src/models/chat.rs` | Client conversation event sync and chat state |
