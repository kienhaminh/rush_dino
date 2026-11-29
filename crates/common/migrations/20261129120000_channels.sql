-- Outside chats a bot's account sits in, the bots seated there, the people writing there,
-- and every message in and out. Enforces docs/features/channels.md.
CREATE TABLE IF NOT EXISTS channels (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL CHECK (platform IN ('telegram')),
    external_chat_id TEXT NOT NULL,
    external_thread_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL CHECK (kind IN ('dm', 'group', 'topic')),
    title TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'active', 'paused', 'blocked')),
    notes TEXT NOT NULL DEFAULT '',
    conversation_id TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (platform, external_chat_id, external_thread_id)
);

CREATE TABLE IF NOT EXISTS channel_seats (
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('lead', 'member', 'observer')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (channel_id, bot_id)
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_channel_seats_one_lead
    ON channel_seats(channel_id) WHERE role = 'lead';
CREATE INDEX IF NOT EXISTS idx_channel_seats_bot ON channel_seats(bot_id);

CREATE TABLE IF NOT EXISTS channel_participants (
    platform TEXT NOT NULL CHECK (platform IN ('telegram')),
    platform_user_id TEXT NOT NULL,
    display_name TEXT NOT NULL DEFAULT '',
    username TEXT,
    role TEXT NOT NULL DEFAULT 'customer' CHECK (role IN ('staff', 'customer', 'blocked')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (platform, platform_user_id)
);

CREATE TABLE IF NOT EXISTS channel_messages (
    id TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    platform_message_id TEXT,
    sender_user_id TEXT,
    sender_name TEXT,
    bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL,
    reply_to_platform_message_id TEXT,
    text TEXT NOT NULL,
    state TEXT NOT NULL
        CHECK (state IN ('received', 'routed', 'held', 'pending', 'sending', 'sent', 'failed', 'skipped')),
    error TEXT,
    source_ref TEXT UNIQUE,
    agent_message_id TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_channel_messages_platform
    ON channel_messages(channel_id, direction, platform_message_id)
    WHERE platform_message_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_channel_messages_channel
    ON channel_messages(channel_id, created_at);
CREATE INDEX IF NOT EXISTS idx_channel_messages_pending
    ON channel_messages(state) WHERE state IN ('pending', 'sending');
CREATE INDEX IF NOT EXISTS idx_channel_messages_agent_message
    ON channel_messages(agent_message_id) WHERE agent_message_id IS NOT NULL;

-- The server-built channel card of a channel turn (docs/features/channels.md#channel-turns).
ALTER TABLE agent_messages ADD COLUMN channel_card TEXT;
