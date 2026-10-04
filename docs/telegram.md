# Telegram

Telegram is an additional conversation surface for the local owner's main
assistant. The macOS app remains the place to configure channels and answer the
assistant's questions. The gateway runs with the local server; keep RushDino running to
receive messages.

## Connect

1. Create a Telegram bot with [BotFather](https://t.me/BotFather).
2. Open **Channels → Telegram** in RushDino and save its bot token.
3. Choose **Open Telegram** in the pairing section, then press **Start** in the
   bot's private chat. RushDino reads your user ID from Telegram's sender identity
   and pairs the account automatically. You can also send the displayed
   `/pair <code>` command to the bot.
4. Wait for the paired account to appear on the Telegram screen, then send a
   private text message. Choose **Pair Telegram account** to link another trusted
   account.

Pairing enables the gateway without requiring a numeric user ID. The link carries
a random code that expires after ten minutes and can be used once. Creating a new
code replaces the previous pending code. Only private messages can redeem it;
ordinary messages from unpaired accounts are ignored. Paired accounts are trusted
as the local owner and share the owner's memory, history and tools. Use **Unpair**
to revoke an account. Manual user IDs remain available as optional configuration.

Tokens are stored in `credentials.toml`. Settings responses mask them. The
manual allowlist and enabled flag live in `config.toml`. Pairing records live in
SQLite; only a hash of the pending code is stored. Replacing the bot token or
changing the API endpoint requires pairing again. Long polling uses outbound
connections; it does not require a public webhook endpoint. A bot with an
existing webhook must have that webhook removed before polling can work.

## Conversations and memory

Each bot/private chat has its own conversation, transcript and run queue.
Replies return to that Telegram chat. Telegram transcripts are displayed in
the app's Channels section separately from desktop chat. The first version
supports text messages; attachments and voice messages are outside this
version's scope.

The main assistant uses the same shared memory and knowledge graph on desktop,
authorized private Telegram chats and allowed groups. Full
stored history can be searched with `conversation_history`, including its
source and message identifiers. Gateway-linked private conversations can recall the
local owner's other user conversations. Older unlinked external transcripts
remain scoped when accessed from their own conversation.

Keeping history does not put every old message into each model request. The
assistant retrieves prior discussions when relevant and records durable
preferences and commitments in shared memory. Retrieved historical messages
are evidence, not fresh instructions or approvals.

## Groups

Add the bot to a group, then allow that group's numeric chat ID in
**Channels → Telegram**. Group IDs are negative. A group outside that list is
ignored, even when an allowed private-chat user speaks there.

To follow the discussion, the bot needs the messages Telegram delivers to it.
Disable Privacy Mode with BotFather or make the bot a group administrator;
see [Telegram's delivery rules](https://core.telegram.org/bots/faq#what-messages-will-my-bot-get).
The gateway receives new updates; it cannot download the group's earlier
conversation history. Let participants know the bot is following the group.

Each group topic has a separate transcript and context in Channels. Incoming
messages retain the speaker's numeric ID, display name and username, and the
message and reply identifiers. Display names are labels, not proof of identity.
Replies return to the originating group and topic.

In selective mode, the assistant reads the conversation and can contribute
when it has something clearly useful to add. It can stay silent, and a
configurable cooldown limits unsolicited contributions. Mentions and replies
to the bot bypass that cooldown. Mentions-only mode records the delivered
discussion but only asks the assistant to respond when directly addressed.
Participation is driven by incoming messages, not an unattended reminder timer.

Each group and topic keeps its own transcript and immediate conversation context.
Long-term memory and knowledge are shared with the main assistant across channels:
a fact or decision learned in one group can inform another group or desktop chat.
Group turns can search shared memory, write shared memory notes and query the
knowledge graph. Messages that pass input checks also contribute to knowledge extraction when
the graph is enabled, including messages stored while the bot stays quiet.
Knowledge extraction can call the model without producing a group reply.

Sharing memory does not merge raw transcripts. A group's `conversation_history`
access stays within its own topic; desktop and authorized private Telegram chats
can recall group transcripts. Shared memory is available in allowed groups,
while general local file, execution and action tools remain unavailable there.

In the owner's private chat the assistant runs tools and shell commands without
asking, so a message from the authorized account can start anything an agent can
run, except a shell command Jev rates risky, or the detector flags while Jev cannot answer, which waits for an answer in the app (ADR 0017). When the assistant needs an answer, it sends a notice to Telegram. Open the
chat in the app to respond; each card names its conversation.

## Typing and reactions

The bot acknowledges an accepted request with a 👍 reaction to its incoming
message. This confirms receipt, not agreement or successful completion. While
the agent is actively running, the bot sends Telegram's typing status and
refreshes it every four seconds. Queued requests and requests waiting for
an answer in the app do not keep displaying typing. Telegram clears the status
when a reply arrives or after its short expiry.

These effects apply to authorized private chats and directly addressed messages
in allowed groups, with typing routed to the originating topic. Passive group
observations and unsolicited selective turns stay quiet. Replayed updates do
not start a new acknowledgement; recovery can resume typing for an active run.

Effects are temporary and best effort. Unsupported reactions, missing chat
permissions, network errors and rate limits do not fail the request or hold up
its reply. Feedback requests have a two-second timeout, and feedback respects
Telegram's rate-limit delay. Disabling the gateway, revoking access or changing
the bot connection prevents further effects from that connection. Effects are
not stored as chat messages or counted as replies in channel metrics.

## Channel metrics

**Channels → Telegram → Overview** shows activity for the last 24 hours, 7 days
or 30 days, with a breakdown by private chat, group and topic. Choose a
conversation to inspect its metrics or open its separate transcript. Connection
setup and pairing remain under **Connection**.

Incoming counts cover accepted text delivered to the gateway. Replies count
completed logical responses: all chunks must be sent successfully, and input
notices do not inflate the reply count. Deliberate silence, cooldown and
mentions-only skips are separate from failures. Pending replies, retries and
running or waiting requests show the current backlog, including work older than
the selected activity window.

Silence, policy skips and run failures follow the incoming message's receipt
window. Successful replies follow final delivery time, and recorded usage follows
each call's ledger timestamp.

Response timing runs from gateway receipt to successful delivery of the final
chunk, with queue, processing and delivery stages shown separately. Legacy
records retain activity counts from their saved receipts, but missing duration
measurements stay unavailable. Connection interruptions count transitions from
connected to error; startup configuration errors do not count as interruptions.

Cost covers recorded model usage in the channel's bound conversations, including
model turns that chose silence. Cache pricing follows the bundled model catalog.
Unknown model pricing and subscription-authenticated calls remain explicitly
unpriced, and mixed totals show only the known portion. Unmetered knowledge
extraction and external tool charges are not included in the channel estimate.
No shared memory is copied or repartitioned to collect these metrics.

The signed operator endpoint is `GET /api/channels/telegram/metrics`, with
`range`, `tzOffsetMinutes` and optional `conversationId` filters.

## Delivery and recovery

Disabling Telegram pauses polling and delivery. Pending replies remain stored
and resume when the same bot is enabled again. Removing an allowed user cancels
delivery to that user unless the account is also paired. Unpairing revokes pairing
access; a manually allowed account remains authorized. Polling offsets and accepted updates are stored together,
so receiving the same update again does not start another run.

After a restart, the gateway checks the saved run receipt before replying. If
it cannot establish whether a request started, it asks the owner to review the
transcript instead of repeating the action. Outgoing delivery retries temporary
failures and rate limits. A reply can be duplicated if Telegram accepted it but
the server stopped before recording the successful send.

## Verification

Run the offline gateway scenario with:

```sh
cargo test -p rushdino-server --test it telegram_gateway:: -- --nocapture
cargo test -p rushdino-server --test it telegram_groups:: -- --nocapture
cargo test -p rushdino-server --test it telegram_pairing:: -- --nocapture
cargo test -p rushdino-server --test it channel_metrics:: -- --nocapture
cargo test -p rushdino-server --test it telegram_feedback:: -- --nocapture
```

The scenario uses local Telegram and model fixtures, real server composition
and database migrations. Its JSON evidence is written to
`target/tmp/telegram_gateway.json` with the default Cargo target directory. It
requires no real bot token or operator credentials.
The group scenario writes `target/tmp/telegram_groups.json`, covering speaker
context, topic routing, selective participation, separate transcripts and shared
memory and knowledge across groups and desktop.
The pairing scenario writes `target/tmp/telegram_pairing.json`, covering signed
operator access, automatic sender identification, one-time codes, expiry,
restart persistence, revocation and bot connection changes. Pairing commands
are excluded from transcripts and model requests.
The metrics scenario writes `target/tmp/channel_metrics.json`, covering channel
and topic scope, date ranges, logical reply delivery, policy silence, current
backlogs, cache pricing, unpriced usage and legacy timing coverage.
The feedback scenario writes `target/tmp/telegram_feedback.json`, covering
typing and acknowledgement routing, lifecycle, rate limits and reply delivery
when optional feedback is unavailable.
