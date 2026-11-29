-- Link a reused final reply to its progress event independently of lossy traces (ADR 0090).
ALTER TABLE user_notifications ADD COLUMN final_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL;
