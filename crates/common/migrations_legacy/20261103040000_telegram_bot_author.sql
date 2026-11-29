-- Preserve Telegram sender identity across restarts and receipt recovery.
ALTER TABLE telegram_updates ADD COLUMN author_is_bot INTEGER NOT NULL DEFAULT 0 CHECK (author_is_bot IN (0, 1));
CREATE INDEX idx_telegram_updates_topic ON telegram_updates(bot_id, chat_id, COALESCE(message_thread_id, 0), update_id);
