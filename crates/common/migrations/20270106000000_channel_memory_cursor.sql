-- Track the last channel message rowid reviewed by Dreaming's chat_memory stage.
ALTER TABLE channels ADD COLUMN memory_message_rowid INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_channel_messages_by_channel_rowid ON channel_messages(channel_id);
