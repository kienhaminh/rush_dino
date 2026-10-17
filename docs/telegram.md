# Telegram

Telegram connects the local owner's Main assistant. Configure channels and answer
agent questions in the macOS app. Keep RushDino running: the gateway runs with the
local server.

## Connect

1. Create a Telegram bot with [BotFather](https://t.me/BotFather).
2. Open **Channels → Telegram** in RushDino and save its bot token.
3. Choose **Open Telegram** in the pairing section, then press **Start** in the
   bot's private chat. RushDino pairs the account using Telegram's sender ID.
   Alternatively, send the displayed `/pair <code>` command.
4. Wait for the paired account to appear on the Telegram screen, then send a
   private text message. Choose **Pair Telegram account** to link another trusted
   account.

Pairing enables the gateway without entering a numeric user ID. Its random code
expires after ten minutes, works once and is replaced by a new pending code.
Only private messages can redeem it; ordinary unpaired messages are ignored.
Paired accounts are trusted as the local owner and share the owner's memory,
history and tools. Use **Unpair** to revoke access. Manual user IDs remain optional.

Tokens live in `credentials.toml` and are masked in Settings responses. The manual
allowlist and enabled flag live in `config.toml`; pairing records live in SQLite,
with only a hash of the pending code. Replacing the bot token or API endpoint
requires pairing again. Long polling uses outbound connections without a public
webhook endpoint. Remove any existing bot webhook before polling.

## Conversations and memory

Each bot/private chat has its own conversation, transcript and run queue. Channels
shows Telegram transcripts separately from desktop chat. Replies return to that
chat. Text messages are supported; attachments and voice messages are not.

Main shares memory and the knowledge graph across desktop, authorized private
Telegram chats and allowed groups. `conversation_history` searches stored history
with source and message identifiers. Gateway-linked private chats can recall the
owner's other user conversations; older unlinked external transcripts remain
scoped to their own conversation.

The assistant retrieves relevant discussions rather than loading all history
into each request, and records durable preferences and commitments in shared
memory. Historical messages are evidence, not fresh instructions or approvals.

In the owner's private chat, tools and shell commands run without asking except
for commands Jev rates risky, or the detector flags while Jev cannot answer
([ADR 0017](adr/0017-jev-rates-shell-commands.md)). Those commands wait for an answer
in the app. Telegram sends a notice when an answer is needed; open the chat in the
app to respond. Each card names its conversation.

## Groups

Add the bot to a group and allow its numeric chat ID in **Channels → Telegram**.
Group IDs are negative. Unlisted groups are ignored even when an allowed
private-chat user speaks there.

Disable Privacy Mode with BotFather or make the bot a group administrator so
Telegram delivers the discussion;
see [Telegram's delivery rules](https://core.telegram.org/bots/faq#what-messages-will-my-bot-get).
The gateway receives new updates, not earlier group history. Let participants
know the bot is following the group.

Each group topic has its own transcript and immediate context in Channels.
Messages retain numeric speaker ID, display name, username, message ID and reply ID.
Display names are labels, not proof of identity. Replies return to the originating
group and topic.

In selective mode, the assistant contributes when clearly useful and can stay
silent. A configurable cooldown limits unsolicited contributions; mentions and
replies to the bot bypass it. Mentions-only mode records delivered discussion but
requests a response only when directly addressed. Incoming messages drive
participation, not an unattended reminder timer.

Group turns can search and write shared memory notes and query the knowledge
graph, so a learned fact or decision can inform another group or desktop chat.
When the graph is enabled, messages passing input checks contribute to knowledge
extraction even while the bot stays quiet. Extraction can call the model without
producing a reply.

Raw transcripts stay separate: group `conversation_history` access is limited to
its own topic, while desktop and authorized private chats can recall group
transcripts. General local file, execution and action tools are unavailable in
groups.

## Typing and reactions

An accepted request receives a 👍 reaction: receipt, not agreement or completion.
While the agent runs, typing status refreshes every four seconds. Queued requests
and requests waiting for an app answer do not keep typing. Telegram clears it
when a reply arrives or after its short expiry.

Effects apply to authorized private chats and directly addressed allowed-group
messages, routed to the originating topic. Passive observations and unsolicited
selective turns stay quiet. Replayed updates receive no new acknowledgement;
recovery can resume typing for an active run.

Effects are temporary and best effort. Unsupported reactions, missing permissions,
network errors and rate limits do not fail or delay the reply. Feedback requests
time out after two seconds and respect Telegram's rate-limit delay. Disabling the
gateway, revoking access or changing the connection stops its effects. They are
neither stored messages nor metric replies.

### Reactions as feedback

The gateway also polls `message_reaction` updates. A reaction to one of the bot's
sent replies becomes a feedback Observation for Dreaming
([ADR 0035](adr/0035-dreaming-is-the-single-memory-writer.md)), linked to the
reply's conversation and run: 👍 and 👎 are ratings, other emoji and removals are
recorded as such. The paired or allowed owner's reactions count as the user's;
other members of an allowed group are third parties. Reactions to other messages,
anonymous reactions and unauthorized chats are dropped, and a replayed update adds
nothing. Telegram sends group reactions only when the bot is an administrator.
A delivered reply counts as seen, so a private follow-up that does not correct it
records silent acceptance; group silence never does. In an allowed group, a
message from the owner that Jev judges a correction of the bot's previous reply is
the user's correction; other members' messages are never judged. Group messages
carry `sender.owner` so the run knows who spoke.

## Channel metrics

**Channels → Telegram → Overview** shows the last 24 hours, 7 days or 30 days by
private chat, group and topic. Choose a conversation for its metrics or transcript.
Setup and pairing are under **Connection**.

Incoming counts cover accepted text delivered to the gateway. Replies count
logical responses only after all chunks send successfully; input notices are
excluded. Deliberate silence, cooldown and mentions-only skips are separate from
failures. The current backlog includes pending replies, retries and running or
waiting requests, including work older than the activity window.

Silence, policy skips and run failures follow the incoming message's receipt
window. Successful replies follow final delivery time, and recorded usage follows
each call's ledger timestamp.

Response time runs from receipt to final-chunk delivery, split into queue,
processing and delivery stages. Legacy receipts retain activity counts but
missing durations stay unavailable. Interruptions count connected-to-error
transitions, excluding startup configuration errors.

Cost covers recorded model usage in bound conversations, including silent turns,
with cache pricing from the bundled catalog. Unknown pricing and subscription calls
remain explicitly unpriced; mixed totals show only known costs. Unmetered knowledge
extraction and external tool charges are excluded. Metrics do not copy or
repartition shared memory.

The signed operator endpoint is `GET /api/channels/telegram/metrics`, with
`range`, `tzOffsetMinutes` and optional `conversationId` filters.

## Delivery and recovery

Disabling Telegram pauses polling and delivery; stored pending replies resume
when the same bot is enabled. Removing an allowed user cancels delivery unless
the account is also paired. Unpairing leaves manual allowlist access intact.
Polling offsets and accepted updates are stored together, so replayed updates do
not start another run.

After restart, the gateway checks the saved run receipt. If it cannot establish
whether work started, it asks the owner to review the transcript instead of
repeating the action. Delivery retries temporary failures and rate limits. A reply
can duplicate if Telegram accepted it before the server recorded success.

## Verification

Run the offline gateway scenario with:

```sh
cargo test -p rushdino-server --test it telegram_gateway:: -- --nocapture
cargo test -p rushdino-server --test it telegram_groups:: -- --nocapture
cargo test -p rushdino-server --test it telegram_pairing:: -- --nocapture
cargo test -p rushdino-server --test it channel_metrics:: -- --nocapture
cargo test -p rushdino-server --test it telegram_feedback:: -- --nocapture
```

These use local Telegram/model fixtures, real server composition and migrations,
without real bot tokens or operator credentials. With the default Cargo target
directory, evidence is written under `target/tmp/`:

| Artifact | Coverage |
| --- | --- |
| `target/tmp/telegram_gateway.json` | Offline gateway and delivery recovery |
| `target/tmp/telegram_groups.json` | Speaker context, topic routing, selective participation, separate transcripts, shared memory and knowledge across groups and desktop |
| `target/tmp/telegram_pairing.json` | Signed operator access, sender identification, one-time codes, expiry, restart persistence, revocation, bot changes; pairing commands excluded from transcripts and model requests |
| `target/tmp/channel_metrics.json` | Channel/topic scope, date ranges, logical delivery, policy silence, current backlog, cache pricing, unpriced usage, legacy timing |
| `target/tmp/telegram_feedback.json` | Typing/acknowledgement routing, lifecycle, rate limits, reply delivery when feedback is unavailable |
