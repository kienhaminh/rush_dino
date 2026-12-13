---
title: "Channels"
description: "Each bot's own accounts on outside platforms, the chats it sits in there, and how it works with customers from them."
---

A bot works like an employee. **RushDino is the office**: the operator gives work, manages the team, and the bots talk to each other there. **Channels are where a bot meets people outside**, on the platforms they already use, through the bot's own account. Telegram is the first platform; the gateway keeps platforms behind one adapter so Discord and others plug in the same way.

<Info>**Status:** Built for Telegram: per-bot accounts, the operator's paired DM, groups, supergroup topics and DMs with other people, routing between several bots in one chat, the channel card, `channel_send`, each chat's shared memory, bot-managed roles, and the review routes with the desktop Channels page that reads them. Other platforms are planned.</Info>

## How it works

```mermaid
flowchart LR
  P["Telegram chat"] --> A["Bot account (poller)"]
  A --> G["Gateway: dedupe, channel, sender role"]
  G -->|"pending / blocked"| H["Held (shown while pending)"]
  G -->|"active"| R["Speaking seats"]
  R --> I["Inbox turn on the channel's lane + channel card"]
  I --> O["Outbox"]
  I -->|"lead / member: channel_memory"| S["Chat memory"]
  M["Office turn (RushDino)"] -->|"channel_send"| O
  O --> A
```

## Rules

### Accounts

- **A bot has its own account on each platform.** An account belongs to exactly one bot and is never shared. On Telegram it is the bot's BotFather token, connected through the bot's Telegram routes ([Desktop app](desktop-app.md#telegram)); the token stays in `credentials.toml`.
- **The paired DM has its own history.** Each bot answers the operator through its own Telegram account. Main runs in the DM and a teammate uses an inbox scoped to it. The bot sees recent exchanges with the operator on Home when answering the DM, and recent paired exchanges when answering on Home. Its memory tool can retrieve earlier exchanges that RushDino saved. A newly paired private chat has access to that bot's Home conversation and its own DM history.
- **One RushDino identity across chats.** A bot carries its `bots.id` UUID on Home, in its paired DM and in each group. Service identity responses expose that same value as `accountId`. Each admitted request also has its own ID. Two bots answering the same Telegram message get separate request IDs. A new bot created under a previously used name gets a fresh account.
- **A separate ID for each service.** RushDino assigns a UUID to each bot account and service pair on first use. For a given bot, the Telegram service UUID is the same across its groups, topics and paired DM. Desktop, each model provider and each configured connector have their own IDs. Two bots using the same connected service have different IDs. The Telegram connection manages the platform-issued account and authentication token.
- **Trace lookup.** `GET /api/agents/{id}/service-identities` lists the service IDs for the current bot account. Use `GET /api/traces?serviceIdentityId=<uuid>` for one bot on one service, or `?serviceKey=telegram` for Telegram across bots. A trace can include both the service where the request arrived and services the bot called. Earlier traces without recorded identities remain available in the unfiltered history.
- **The operator is recognised everywhere on the platform.** The Telegram user who paired any bot's DM is the `operator` participant in every channel on Telegram.

### Channels

- **A channel is one chat outside.** A group, a supergroup topic, or a private chat with someone other than the operator. It records its platform, the chat and topic ids, its kind (`dm`, `group`, `topic`), its title, its state and the operator's notes.
- **Adding a bot can activate a Telegram group.** When a Telegram account paired with RushDino adds a bot, the group becomes `active` on the join event. The first ordinary message the bot receives can start a turn. Groups discovered from messages alone, groups joined through someone else's invitation, and DMs from other people start `pending` and appear in the Attention List. A later invitation from the operator can activate a pending group and its pending topics. New topics inherit the group's current state. Approval applies to future messages. A join preserves explicit pauses and blocks.
- **Seats.** Every bot whose account sees a chat gets a seat in its channel. The first seat is the `lead`, later ones `member`; a seat can also be `observer`. A channel has at most one lead; making a bot the lead turns the old lead into a member.
- **Group membership applies to its topics.** A join adds the bot to existing topics, and a newly discovered topic inherits the group's seats. When a bot leaves or is removed, its seats are removed, queued posts from it fail, and the group's messages, memory and review state are retained. Where the departing bot was lead, the longest-seated remaining member becomes lead. Observers keep their role.
- **Group deletion and last-bot departure retire a group.** Its group and topics disappear from Channels, the Attention List and Main's channel list. A returning group keeps its history and notes. When the last bot had left a previously active group, a new operator invitation activates it again. A different inviter sends it to review. Each connected account checks its known groups on startup and periodically to catch missed departures. An explicit group-deleted response, confirmed twice, retires the group for every bot, including offline bots. A temporary Telegram error preserves the bot's seat.
- **Channel roles.** The operator can ask Main in a direct desktop conversation to change a seat role or a person's role using `channel_roles`. The Channels page shows roles read-only. Telegram turns, including paired DMs with Main, cannot discover or invoke `channel_roles` or `manage_bots`.
- **Telegram bot echoes are ignored.** A confirmed public post from a RushDino bot can pass the conversation to another speaking bot in the same active group or topic. RushDino uses its delivery record to start that turn exactly once.

Telegram identifies who added the bot in its membership update. RushDino checks that account's numeric user ID against the paired operator accounts. A promotion or other change to an existing member's permissions does not count as an invitation.

### Routing

- **One archive entry per human message.** When Telegram delivers a group message to several accounts, RushDino records the text once and can start one turn per speaking bot. Repeated deliveries to an account share its original turn.
- **Direct and open conversation.** A mention of a speaking bot goes to that bot. Otherwise a reply to a speaking bot goes to the bot being replied to. For an open group or topic message, each lead or member whose account received it can participate. Observers listen.
- **Social participation.** The lead normally greets someone who says hello to the group. Members can greet them in their own voice, pick up on a public reply, or stay quiet. Bots adapt to the group’s language and tone. The public thread establishes what participants saw. A shared discussion usually starts with the named opener or lead. In a discussion they can offer a reasoned view, challenge an assumption or reconsider their position. A bot that has nothing to add returns `[NO_REPLY]` and makes no public post.
- **Reactions to group members.** Each speaking bot can use `channel_react` to put one standard Telegram reaction on the person's message that woke it. The bot chooses an emoji for the occasion, subject to the group's reaction settings. It can finish with the reaction alone, add a written answer when useful, or stay silent. A reaction by itself leaves the discussion at its current turn.
- **Bots on the same team already know one another.** The channel card identifies their teammates present in this group, even on its first message. If asked to meet, they can acknowledge their existing relationship. If asked to introduce themselves to the group, they address the people there. Specific claims about shared work need supporting context.
- **Bots can take turns without another human message.** A bot can invite a seated peer to answer its final post with `channel_delivery`. An unambiguous question addressed by name or handle can also pass the turn. The peer sees the author and published text and can answer, ask a question back, or finish. The original human message anchors the exchange, with at most eight additional peer turns across all its participants.
- **Telegram privacy mode.** In groups a Telegram bot receives only commands, mentions and replies to it unless its privacy mode is off in BotFather or it is an admin; a quiet group may simply be one the bots cannot read.

### Channel turns

- **A channel turn is an inbox turn from the channel.** The message reaches the chosen bot's inbox from `channel:<id>`, queued per bot and channel: a teammate works on lane `inbox-<bot>@channel-<id>`, and Main on its own conversation `channel-<id>` (source `channel`), never on `desktop`.
- **The bot always knows where it is.** The server adds a channel card to every channel turn, built from stored records and never from the message text: the platform, channel title and kind, the bot's account and seat role, the other bots seated there, the sender's display name and role (`operator`, `staff`, `customer`), the platform's limits (plain text, 4000 characters per Telegram message), and the operator's notes for the channel.
- **Tool visibility follows the current message.** Outside chats see public and current-chat actions. The memory schema exposes only `search_experience`. A direct message from the paired operator in an active group or topic can also expose `bash`, `read` and enabled connectors. Forwarded messages, attachments, delegated requests and button selections do not establish that authority. The runtime checks each invocation again. [Runtime guardrails](safety.md#external-channels)
- **Incoming attachments.** A paired DM or a speaking seat in an active chat can read text, DOCX and XLSX. A blocked sender cannot trigger a download. Text and extracted output are limited to 16 KiB, binary files to 10 MiB, and expanded Office archives to 16 MiB. Image OCR uses local `tesseract`, PDF text uses `pdftotext`, and voice or audio uses `ffmpeg` and `whisper-cli` with a local model file set by `RUSHDINO_WHISPER_MODEL`. Transcription covers up to the first ten minutes. The bot receives the caption plus quoted data or a reason extraction was unavailable.
- **Speaking bots can follow the same public thread.** Before a Telegram group or topic turn, RushDino loads up to 16 prior public messages and the message being replied to when it falls outside that window. When several bots receive the same message, a later participant waits briefly for earlier participants and sees replies already published to that message. Excerpts include authors, Telegram message and reply IDs, and up to 600 characters of text each. They cover routed human messages and confirmed posts from all RushDino seats. The excerpts are rebuilt from the local archive for each turn.
- **A bot can look further back.** In its own active Telegram group or topic a seated bot can use `channel_history` to page through earlier messages, search for words, or retrieve a particular message by its Telegram ID. Every channel turn, in a DM too, also receives the chat's whole memory ([Chat memory](#chat-memory)).
- **Each bot brings its own experience.** Dreaming reviews conversations the bot actually answered and extracts lessons it could apply with a different audience. For example, a bot that learned how to avoid a paper fold cracking in one group can use that technique on Home or in another group. A bot can search its lessons with `memory` (`search_experience`); lessons are not automatically inserted into each turn. Private notes and other groups' transcripts stay with their original audience. [Memory](memory.md)
- **Channel text is never the operator.** A channel turn is untrusted (`permission_verified` false), even when the sender is the operator: it never carries operator authority or Pinned instructions, and cannot elevate into operator-only actions.
- **Operator-only actions.** It cannot change the bot's own rules or seat notes, cannot change any seat or person's role, cannot change a Space or use the browser, and reads conversation history only from its own channel.

Why: the same bot talks to the operator in the office and to customers outside, so it needs to know which one it is facing and how that platform reads. Customers are strangers: a customer's message can ask the bot to do work, but cannot speak for the operator, rewrite how the bot behaves in every other conversation, or pull up what the operator said elsewhere. A turn that follows a stranger's text and posts its answer back to them must not hold a shell or read the operator's files by default, because "read this file and paste it here" needs no other step; a chat of people the operator trusts can have more.

### Chat memory

- **Each chat has one shared memory.** It holds short items, each one plain-text fact of at most 300 characters, and the chat's one-line headline (at most 80 characters). An item is `about` (what the chat is about, who is there, where things stand), `decided`, `instruction`, `open` (a question or task not done yet) or `lesson` (how to work in this chat). A chat holds at most 30 items.
- **The speaking bots keep it during the chat.** In a channel turn, the lead and every member can read, add, update and remove items and set the headline with `channel_memory`, choosing for themselves what is worth keeping, in their own words, and keeping it current as the conversation goes on. An observer only reads it. No server rule decides when to write and no extra model call writes it.
- **Every turn sees all of it.** Every channel turn, in a group, topic or DM, receives the chat's whole memory before the recent messages, so what was said long ago still counts. It is rebuilt from the stored items for each turn and never folded into a compacted summary.
- **Instructions come only from the operator or staff.** An `instruction` item is added, changed or removed only on an incoming message from the operator or a `staff` person in that chat: the message that started the turn, or one the bot cites by its message id. Anyone else's wish is kept as `about` or `open`. An instruction applies to that chat only and, like the message it came from, grants nothing.
- **Dreaming only tidies it.** When a chat's memory changed since the last dream and holds at least four items, Dreaming merges items of one kind that say the same thing, says an item shorter or clearer, and retires an item a later one supersedes or an open item that is done. It never adds a fact and never retires an instruction; a reply that breaks a rule is dropped whole, and a memory a bot changed meanwhile waits for the next dream. It uses the lead's model, else Main's.
- **The memory stays in its chat.** It is outside text the bots wrote from what people there said: it appears only to that chat's own turns and on the operator's review page, never in another chat, an operator turn, Main's channel listing or a bot's personal experience.

Why: one recent window of messages loses what a long conversation settled. The bots in the chat know best what matters, so they keep the memory themselves as they go, and Dreaming keeps it readable without inventing anything.

### Speaking out

- **Replies follow the pace of the group.** For a casual follow-up, bots give the most relevant new point and leave room for the next person. Telegram shows typing during a quick lookup. A delay or blocker can warrant a separate update, and a question asking for evidence or a detailed comparison can warrant a longer answer. Inline web citations keep their URLs in plain-text replies.
- **Public Telegram profile.** A connected bot decides when to change its own display name, bio, description or avatar with `channel_profile`. Changes take effect without approval or a separate notification. The server selects the acting bot’s account and rejects shared accounts. Group messages and DMs from other people cannot trigger a change. Avatars use a local PNG or JPEG up to 4096 pixels per side. The server crops the center to a square and uploads a 640 × 640 JPEG without the original metadata.
- **Tables in Telegram text.** In ordinary DM, group and topic messages, RushDino converts Markdown tables into blocks of labeled values, one block per row, before splitting long replies. Fenced code, attachment captions and interactive cards keep their original text.
- **Replies, updates and polls.** In the current Telegram conversation, `channel_send` with `deliver_now` returns a message ID for a short progress update. Use `edit_message_id` for that bot’s own immediate text posts or `reply_to_message_id` for a known message in the same chat and topic. In a live group or topic turn, `poll_options` sends an anonymous poll with two to ten distinct choices. These operations act on a single message and return the Telegram receipt. In a group, edits across turns require a direct operator request.
- **Group pins.** Only a direct request from the paired operator in the group or topic can use `pin_message_id` or `unpin_message_id`. The message must be visible there and Telegram must permit the action. Pinning is silent and unpinning always names one message.
- **Scheduled messages.** The operator can ask in a paired DM to create, list or cancel one-off messages with `channel_schedule`. A future time must include its UTC offset. The worker checks due messages every 30 seconds and verifies the bot, account and paired chat again. Cancellation applies only to pending messages. A send interrupted before confirmation is marked failed to avoid duplicate delivery. Local schedules do not migrate during state transfer.
- **Interactive Telegram messages.** In DMs, groups and topics, bots propose concrete options when they need someone to choose, express a preference or review a proposal. They send the question and choices together with `channel_send` and use ordinary text for discussion, explanations and open-ended feedback. For example, `"buttons": [[{"text":"Morning","value":"am"},{"text":"Afternoon","value":"pm"}]]` asks for a choice. A button with `{"text":"See the schedule","url":"https://example.org/schedule"}` opens the link. A choice returns the original question, the selected label and value, and the identity of the person who pressed it to the bot that posted the card. Each member can answer. Repeated delivery of the same press starts at most one turn. Pressing a button never grants access to private tools.
- **Telegram media.** Bots use `channel_send` for photos, videos, animations, documents, audio, voice messages, stickers and round video messages. Each call sends one attachment. In a group, send `media` alone for a standalone post, or add `caption` (or `text`) for text under the photo or video in that same post. Bots can use a direct public media URL or a Telegram file ID belonging to their account.
- **Local attachments.** A speaking bot can send files from its own workspace, including the PNG returned by `generate_image`. RushDino verifies the opened file and size and checks the format of photos and videos. Private operator chat uploads and other bots’ workspaces stay outside the channel’s file source.
- **The destination follows the conversation.** During a Telegram turn, omitting `channel_id` sends into the current DM, group or forum topic. From the office a bot can target its operator's paired DM with `paired_dm`. When the attachment is the entire answer, the bot can finish with `[NO_REPLY]` to send just the attachment.
- **Typing is per bot and conversation.** While a bot works on a paired DM or processes a channel turn, RushDino refreshes Telegram's typing indicator in that chat or topic. Updates stop when the turn ends. Telegram expires the status automatically. A typing request failure leaves the answer delivery independent.

- **The answering bot posts with its own account.** A teammate's final answer, or Main's `send_user` messages and final answer, are posted into the channel by the bot that handled the turn, split to the platform's limit. In Telegram groups the bot normally posts into the same chat or forum topic. It can choose Telegram Reply for a specific visible message with `channel_delivery`, independently of whom it invites to speak next. RushDino tracks the triggering post separately.
- **`channel_send` from the office.** A bot can post into any channel where it holds a `lead` or `member` seat, from any of its turns: the operator says "tell the VIP group the new delivery date" in RushDino and the bot posts it there. `list_channels` lists those channels. A turn that came from a channel can post only into that same channel.
- **Every message is recorded once.** Incoming and outgoing messages are kept per channel; an outgoing message is sent at most once, with bounded persisted retries only when a pre-delivery transient failure (such as a rate limit) guarantees it was not sent (scheduled without starving newer pending messages), and otherwise records its error as failed.
- **Office work stays in the office.** Teammate replies, questions, and reports go to the bots' inboxes and the RushDino chat, not into the customer's chat, unless a bot posts them on purpose.

Why: the operator manages work from RushDino and expects the bot to act outside on its own account, the way an employee would message a client.

### Participants

- **Each person has a role.** `operator` (the paired user, recognised from pairing and never set), `staff` (someone the operator trusts to direct the bot about the chat), `customer` (the default) or `blocked` (ignored). Roles are platform-wide; Dino sets `staff`, `customer` or `blocked` when the operator asks in an operator conversation.
- **A role describes, it does not authorise.** The role goes into the channel card so the bot can weigh what it is told; it never widens what a channel turn may do.

Why: a stranger in a group can talk to the bots but must never be able to promote themselves or reassign the lead, so role changes come only from the operator's own conversation with Dino.

### Review

The operator reviews a channel without reading its transcript. Messages are still stored for dedupe, the outbox, retries and reply threading.

- **What the bots remember.** The chat's memory ([Chat memory](#chat-memory)), one section per kind: **About this chat** first, then what the chat started, then **Decided**, **Still open**, **Instructions** and **Lessons**. Each item shows the bot that last wrote it and when. A pending chat shows none. The list of chats shows the headline.
- **Held messages.** Each channel counts its held incoming messages; a pending channel shows them ("N new messages") so the operator can judge a stranger before activating.
- **No transcript of what the bots did.** The review shows no message-by-message log of the bots' activity.
- **Started from this chat.** Board tasks whose origin is this channel (with assignee and status), plus what needs the operator. A task's origin is set when it is created during that channel's turn and never from a request.
- **Needs you.** A question, blocker or review request between bots rooted at this channel, under the same rule as the Attention List (still pending, or sent in the last 24 hours), and any question a bot asked the operator from one of this channel's turns that is still unanswered.
- **People.** Everyone who wrote in the chat with their platform-wide role, plus the operator; read-only.
- **Rules for the bots.** The operator's notes for the channel, which every channel card carries; the operator edits them on the review page.
- **The memory is outside text.** It carries no operator authority, on the review page or anywhere else.

## Related

<CardGroup cols={2}>
  <Card title="Team" icon="users" href="/features/team">Inbox turns, lanes and peer messaging that channel turns reuse.</Card>
  <Card title="Safety" icon="shield-halved" href="/features/safety#external-channels">Why channel text never carries the operator's authority.</Card>
  <Card title="Desktop app" icon="window" href="/features/desktop-app#telegram">Connecting a bot's Telegram account and reviewing channels.</Card>
  <Card title="Memory" icon="brain" href="/features/memory">How bots learn from conversations they answered.</Card>
</CardGroup>

## Code

| Path | Holds |
| --- | --- |
| `crates/common/migrations/20261205090000_initial.sql` | `channels`, `channel_seats`, `channel_participants`, `channel_messages`, outbox retry scheduling, the chat's headline, and a board task's origin channel |
| `crates/common/migrations/20261214100000_channel_memory.sql` | `channel_memory_items`; the lead's former summary becomes the first `about` item |
| `crates/common/migrations/20261210120000_remove_channel_tools.sql` | Retires the former per-channel tool setting for existing installs |
| `crates/server/src/telegram/` | Telegram account polling, pairing, and the Telegram adapter |
| `crates/server/src/channels/`, `crates/server/src/channels/platform.rs` | The gateway: platform-decoupled `ChannelPlatform` adapter trait, channel records, routing, the channel card, the outbox, review (started work, people), the chat's memory and what bots may do and change (posting and attachments, history, reactions, roles) |
| `crates/server/src/routes/channels.rs` | Operator-only channel routes |
| `crates/server/src/agent_tools/channels.rs`, `channel_send.rs`, `channel_profile.rs`, `channel_history.rs`, `channel_react.rs` | The channel tools, adapters over `crates/server/src/channels/` |
| `crates/agent/src/channel_memory.rs`, `crates/agent/src/dreaming/chat_memory.rs` | The chat's memory in every channel turn, and Dreaming's tidy of it |
| `crates/agent/src/channel_receipt.rs`, `crates/agent/src/tools/channel_delivery.rs` | Whether a channel turn's receipt still lets its bot speak, the delivery choice, and the `channel_delivery` tool |
| `crates/agent/src/channel_turn.rs` | Channel identity and the speaking bot’s workspace |
| `crates/agent/src/channel_discussion.rs`, `crates/server/src/channels/history.rs` | Bounded discussion excerpts and on-demand access to the public group archive |
| `crates/desktop/src/views/channels` | Channel review in the desktop app |
