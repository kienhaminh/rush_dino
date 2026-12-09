---
title: "Channels"
description: "Each bot's own accounts on outside platforms, the chats it sits in there, and how it works with customers from them."
---

A bot works like an employee. **RushDino is the office**: the operator gives work, manages the team, and the bots talk to each other there. **Channels are where a bot meets people outside**, on the platforms they already use, through the bot's own account. Telegram is the first platform; the gateway keeps platforms behind one adapter so Discord and others plug in the same way.

<Info>**Status:** Built for Telegram: per-bot accounts, the operator's paired DM, groups, supergroup topics and DMs with other people, routing between several bots in one chat, the channel card, `channel_send`, the lead's summary, bot-managed roles, and the review routes with the desktop Channels page that reads them. Other platforms are planned.</Info>

## How it works

```mermaid
flowchart LR
  P["Telegram chat"] --> A["Bot account (poller)"]
  A --> G["Gateway: dedupe, channel, sender role"]
  G -->|"pending / blocked"| H["Held (shown while pending)"]
  G -->|"active"| R["Router: one bot"]
  R --> I["Inbox turn on the channel's lane + channel card"]
  I --> O["Outbox"]
  I -->|"lead: channel_summary"| S["Headline + summary"]
  M["Office turn (RushDino)"] -->|"channel_send"| O
  O --> A
```

## Rules

### Accounts

- **A bot has its own account on each platform.** An account belongs to exactly one bot and is never shared. On Telegram it is the bot's BotFather token, connected through the bot's Telegram routes ([Desktop app](desktop-app.md#telegram)); the token stays in `credentials.toml`.
- **The operator's private DM is the office line.** The one private chat paired with `/pair <CODE>` keeps the operator's authority and runs as it always has: Main on `desktop`, a teammate through its inbox. Everything below is about every other chat.
- **The operator is recognised everywhere on the platform.** The Telegram user who paired any bot's DM is the `operator` participant in every channel on Telegram.

### Channels

- **A channel is one chat outside.** A group, a supergroup topic, or a private chat with someone other than the operator. It records its platform, the chat and topic ids, its kind (`dm`, `group`, `topic`), its title, its state, the operator's notes and what its bots may use (`restricted` or `full`).
- **New chats start `pending` (fail closed).** The first message a bot's account sees from an unknown chat creates the channel as `pending`. Nothing is answered and no turn runs until the operator sets it `active`; the messages held meanwhile stay held and are not answered later. The operator can also set it `paused` (kept, not answered) or `blocked` (ignored for good). Pending channels appear in the Attention List.
- **Seats.** Every bot whose account sees a chat gets a seat in its channel. The first seat is the `lead`, later ones `member`; a seat can also be `observer`. A channel has at most one lead; making a bot the lead turns the old lead into a member.
- **Roles are bot-managed.** The operator changes a seat role or a person's role by asking Dino (Main) in an operator conversation (Home or the paired DM), which uses `channel_roles`. Only Main in an operator turn can change roles; no channel turn can, whoever writes there, and no route sets them (the Channels page shows them read-only).
- **Bots are never input.** Messages sent by any bot, the bots' own included, never start a turn.

Why: anyone can add a Telegram bot to a group. Holding unknown chats until the operator looks at them keeps strangers from spending the operator's budget or talking to the team uninvited, without asking the operator about every message once a chat is trusted.

### Routing

- **One copy of each message.** Several bots in one chat each receive the same message; the gateway keeps one copy per channel and platform message id, and only that copy is routed.
- **One bot answers.** A message that `@mentions` a seated bot goes to that bot; a reply to a seated bot's message goes to that bot; anything else goes to the lead. An observer is never chosen. If no seat can answer, the message is kept and nobody replies.
- **Telegram privacy mode.** In groups a Telegram bot receives only commands, mentions and replies to it unless its privacy mode is off in BotFather or it is an admin; a quiet group may simply be one the bots cannot read.

### Channel turns

- **A channel turn is an inbox turn from the channel.** The message reaches the chosen bot's inbox from `channel:<id>`, queued per bot and channel: a teammate works on lane `inbox-<bot>@channel-<id>`, and Main on its own conversation `channel-<id>` (source `channel`), never on `desktop`.
- **The bot always knows where it is.** The server adds a channel card to every channel turn, built from stored records and never from the message text: the platform, channel title and kind, the bot's account and seat role, the other bots seated there, the sender's display name and role (`operator`, `staff`, `customer`), the platform's limits (plain text, 4000 characters per Telegram message), and the operator's notes for the channel.
- **Autonomous inside the host boundary.** The bot answers by itself, talks to teammates with `message_agent`, and uses the tools its channel allows under the runtime guardrails ([Safety](safety.md#external-channels)).
- **Channel turns are restricted until the operator widens them.** A channel's tools start `restricted`, existing channels included: its turns keep only `channel_send`, `channel_summary`, `message_agent`, `send_user`, `request_user_input`, `web_search`, `web_fetch`, `skill_search`, `skill_load` and `update_plan`. They have no shell, background process, file, Memory, board, team room, routine, Space, browser or outside MCP tool, and a local CLI runs with none of its own shell or file tools (Codex with `features.shell_tool` off in a read-only sandbox, OpenCode with its reading, searching, shell and edits denied, Antigravity with every MCP call, file read or write and command denied and without RushDino's tools, so an Antigravity bot answers there in text only). The restriction follows the work: a teammate's turn for a message from the channel is a channel turn too. The operator turns on **Full tools** for one channel on the Channels page (asked to confirm), which gives its turns every tool the bot has under the rules below; turning it off saves at once. The prompt names only the tools the turn keeps, and the react loop enforces the same list on every turn.
- **Channel text is never the operator.** A channel turn is untrusted (`permission_verified` false), even when the sender is the operator: it never carries operator authority or Pinned instructions, and cannot elevate into operator-only actions.
- **What a channel turn cannot do, even with full tools.** It cannot change the bot's own rules or seat notes, cannot change any seat or person's role, cannot change a Space or use the browser, and reads conversation history only from its own channel.
- **The lead keeps the chat's summary.** In a channel turn the lead seat may write that channel's headline (one line, at most 80 characters) and summary (one short paragraph, at most 600 characters) with `channel_summary`, as plain text, after meaningful new information. No other seat, no other channel and no office turn can write it, and no extra model call makes it.

Why: the same bot talks to the operator in the office and to customers outside, so it needs to know which one it is facing and how that platform reads. Customers are strangers: a customer's message can ask the bot to do work, but cannot speak for the operator, rewrite how the bot behaves in every other conversation, or pull up what the operator said elsewhere. A turn that follows a stranger's text and posts its answer back to them must not hold a shell or read the operator's files by default, because "read this file and paste it here" needs no other step; a chat of people the operator trusts can have more.

### Speaking out

- **The answering bot replies with its own account.** A teammate's final answer, or Main's `send_user` messages and final answer, are posted into the channel by the bot that handled the turn, split to the platform's limit.
- **`channel_send` from the office.** A bot can post into any channel where it holds a `lead` or `member` seat, from any of its turns: the operator says "tell the VIP group the new delivery date" in RushDino and the bot posts it there. A turn that came from a channel can post only into that same channel.
- **Every message is recorded once.** Incoming and outgoing messages are kept per channel; an outgoing message is sent at most once, with bounded persisted retries only when a pre-delivery transient failure (such as a rate limit) guarantees it was not sent (scheduled without starving newer pending messages), and otherwise records its error as failed.
- **Office work stays in the office.** Teammate replies, questions, and reports go to the bots' inboxes and the RushDino chat, not into the customer's chat, unless a bot posts them on purpose.

Why: the operator manages work from RushDino and expects the bot to act outside on its own account, the way an employee would message a client.

### Participants

- **Each person has a role.** `operator` (the paired user, recognised from pairing and never set), `staff` (someone the operator trusts to direct the bot about the chat), `customer` (the default) or `blocked` (ignored). Roles are platform-wide; Dino sets `staff`, `customer` or `blocked` when the operator asks in an operator conversation.
- **A role describes, it does not authorise.** The role goes into the channel card so the bot can weigh what it is told; it never widens what a channel turn may do.

Why: a stranger in a group can talk to the bots but must never be able to promote themselves or reassign the lead, so role changes come only from the operator's own conversation with Dino.

### Review

The operator reviews a channel without reading its transcript. Messages are still stored for dedupe, the outbox, retries and reply threading.

- **Headline and summary.** Each channel carries the lead's headline and summary and the time it last wrote them. A channel the lead has not summarised has neither.
- **Held messages.** Each channel counts its held incoming messages; a pending channel shows them ("N new messages") so the operator can judge a stranger before activating.
- **What the bots did.** An activity list, newest first, assembled from stored events with no model call: replies and posts sent or failed in the chat, asks and answers between bots for this chat (inbox messages rooted at its conversation), and board tasks started from it. Each row is a bot, one server-written sentence and a time. A failure adds a short fixed label (for example "Too many requests"), never the raw error. Message text is never part of a sentence; a task title is returned as its own field.
- **Started from this chat.** Board tasks whose origin is this channel (with assignee and status), plus what needs the operator. A task's origin is set when it is created during that channel's turn and never from a request.
- **Needs you.** A question, blocker or review request between bots rooted at this channel, under the same rule as the Attention List (still pending, or sent in the last 24 hours), and any question a bot asked the operator from one of this channel's turns that is still unanswered.
- **People.** Everyone who wrote in the chat with their platform-wide role, plus the operator; read-only.
- **What the bots can use.** The channel's tools, `restricted` or `full`, set by the operator with the same operator-only route as the state and notes.
- **The summary is outside text.** The lead writes it from what people outside said, so it carries no operator authority. It appears only on the operator's review page and to the bots of that channel's own turns: never in the channel card, an operator turn, Main's channel listing or Dreaming.

Why: the operator manages the team, not the conversation. What a chat is about, what the bots did and what waits on the operator answer that faster than a transcript, and the summary costs nothing extra because the lead writes it in a turn it is already taking. Because strangers shape it, it stays out of every place the operator's authority or the team's long-term memory lives.

## Related

<CardGroup cols={2}>
  <Card title="Team" icon="users" href="/features/team">Inbox turns, lanes and peer messaging that channel turns reuse.</Card>
  <Card title="Safety" icon="shield-halved" href="/features/safety#external-channels">Why channel text never carries the operator's authority.</Card>
  <Card title="Desktop app" icon="window" href="/features/desktop-app#telegram">Connecting a bot's Telegram account and reviewing channels.</Card>
  <Card title="Memory" icon="brain" href="/features/memory">Channel conversations stay out of Dreaming.</Card>
</CardGroup>

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/20261205090000_initial.sql` | `channels`, `channel_seats`, `channel_participants`, `channel_messages`, outbox retry scheduling, the lead's headline and summary, and a board task's origin channel |
| `crates/common/migrations/20261208180000_channel_tools.sql` | A channel's tools, `restricted` by default |
| `crates/server/src/telegram/` | Telegram account polling, pairing, and the Telegram adapter |
| `crates/server/src/channels/`, `crates/server/src/channels/platform.rs` | The gateway: platform-decoupled `ChannelPlatform` adapter trait, channel records, routing, the channel card, the outbox, review (activity, started work, people) and what bots may change (summary, roles) |
| `crates/server/src/routes/channels.rs` | Operator-only channel routes |
| `crates/server/src/agent_tools/channels.rs` | The `channel_summary` and `channel_roles` tools |
| `crates/agent/src/channel_turn.rs` | What a channel turn is and may do, and the restricted tool list |
| `crates/agent/src/tools/channel_send.rs` | The `channel_send` tool |
| `crates/desktop/src/views/channels` | Channel review in the desktop app |
