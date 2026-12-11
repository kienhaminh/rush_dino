-- Durable user-visible delivery intents, separate from model tool-call history (ADR 0084).
CREATE TABLE user_notifications (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    run_id TEXT,
    message_id TEXT UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('progress','outcome')),
    text TEXT NOT NULL,
    created_at TEXT NOT NULL,
    CHECK ((kind='progress' AND run_id IS NOT NULL AND message_id IS NULL)
        OR (kind='outcome' AND message_id IS NOT NULL))
);
CREATE INDEX user_notifications_conversation ON user_notifications(conversation_id, created_at);
CREATE INDEX user_notifications_run ON user_notifications(run_id, kind, created_at);
