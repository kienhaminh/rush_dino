-- Each outside chat's shared memory: short items its speaking bots keep during the chat and
-- Dreaming tidies (docs/features/channels.md#chat-memory). Untrusted text from the chat.
CREATE TABLE channel_memory_items (
    id TEXT PRIMARY KEY NOT NULL,
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('about', 'decided', 'instruction', 'open', 'lesson')),
    text TEXT NOT NULL,
    -- The message an item came from; required for an instruction (the operator or staff).
    source_message_id TEXT REFERENCES channel_messages(id) ON DELETE SET NULL,
    written_by TEXT REFERENCES bots(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_channel_memory_items_channel ON channel_memory_items(channel_id, created_at);

-- The lead's earlier summary becomes the chat's first "about" item, so nothing is lost.
INSERT INTO channel_memory_items (id, channel_id, kind, text, written_by, created_at, updated_at)
SELECT 'summary:' || c.id, c.id, 'about', trim(c.summary),
       (SELECT s.bot_id FROM channel_seats s WHERE s.channel_id = c.id AND s.role = 'lead'),
       COALESCE(c.summary_updated_at, c.updated_at), COALESCE(c.summary_updated_at, c.updated_at)
FROM channels c
WHERE trim(c.summary) <> '';

ALTER TABLE channels DROP COLUMN summary;
ALTER TABLE channels DROP COLUMN summary_updated_at;

-- When Dreaming last tidied the chat's memory; items changed later are tidied next.
ALTER TABLE channels ADD COLUMN memory_tidied_at TEXT;
