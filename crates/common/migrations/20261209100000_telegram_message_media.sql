-- Persist one Telegram attachment with its outbox message until delivery is terminal.
CREATE TABLE telegram_message_media (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('url', 'file_id', 'upload')),
    reference TEXT NOT NULL,
    blob BLOB,
    caption TEXT NOT NULL
);

-- Terminal transitions and interrupted-send recovery must release uploads atomically.
CREATE TRIGGER telegram_message_media_release_blob
AFTER UPDATE OF state ON channel_messages
WHEN NEW.state IN ('sent', 'failed')
BEGIN
    UPDATE telegram_message_media SET blob = NULL WHERE message_id = NEW.id;
END;
