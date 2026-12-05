-- Add attempts and next_attempt_at to channel_messages so transient outbox
-- retry schedules survive restarts without head-of-line starvation.
-- Enforces docs/features/channels.md#speaking-out.
ALTER TABLE channel_messages ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE channel_messages ADD COLUMN next_attempt_at INTEGER;

DROP INDEX IF EXISTS idx_channel_messages_pending;
CREATE INDEX IF NOT EXISTS idx_channel_messages_pending
    ON channel_messages(state, next_attempt_at, created_at)
    WHERE state IN ('pending', 'sending');
