-- Adds the lead bot's untrusted headline and summary of each outside chat, and the channel whose
-- turn created a board task. Enforces docs/features/channels.md#review.
ALTER TABLE channels ADD COLUMN headline TEXT NOT NULL DEFAULT '';
ALTER TABLE channels ADD COLUMN summary TEXT NOT NULL DEFAULT '';
ALTER TABLE channels ADD COLUMN summary_updated_at TEXT;

ALTER TABLE bot_tasks ADD COLUMN origin_channel_id TEXT REFERENCES channels(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS idx_bot_tasks_origin_channel
    ON bot_tasks(origin_channel_id, created_at)
    WHERE origin_channel_id IS NOT NULL;
