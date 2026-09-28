ALTER TABLE telegram_updates ADD COLUMN chat_type TEXT;
ALTER TABLE telegram_updates ADD COLUMN chat_title TEXT;
ALTER TABLE telegram_updates ADD COLUMN message_date INTEGER;
ALTER TABLE telegram_updates ADD COLUMN message_thread_id INTEGER;
ALTER TABLE telegram_updates ADD COLUMN author_display_name TEXT;
ALTER TABLE telegram_updates ADD COLUMN author_username TEXT;
ALTER TABLE telegram_updates ADD COLUMN reply_to_message_id INTEGER;
ALTER TABLE telegram_updates ADD COLUMN reply_to_author_id INTEGER;
ALTER TABLE telegram_updates ADD COLUMN reply_to_author_display_name TEXT;
ALTER TABLE telegram_updates ADD COLUMN reply_to_author_username TEXT;
ALTER TABLE telegram_updates ADD COLUMN reply_to_text TEXT;
ALTER TABLE telegram_updates ADD COLUMN entities_json TEXT;
ALTER TABLE telegram_updates ADD COLUMN direct_addressed INTEGER NOT NULL DEFAULT 0;

CREATE TABLE telegram_group_bindings (
  bot_id INTEGER NOT NULL,
  chat_id INTEGER NOT NULL,
  thread_id INTEGER NOT NULL DEFAULT 0,
  conversation_id TEXT NOT NULL UNIQUE REFERENCES conversations(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  last_proactive_at TEXT,
  created_at TEXT NOT NULL,
  PRIMARY KEY (bot_id, chat_id, thread_id)
);

CREATE INDEX idx_telegram_group_bindings_conversation
  ON telegram_group_bindings(conversation_id);

ALTER TABLE telegram_outbox ADD COLUMN message_thread_id INTEGER;
ALTER TABLE telegram_outbox ADD COLUMN reply_to_message_id INTEGER;
ALTER TABLE telegram_outbox ADD COLUMN is_proactive INTEGER NOT NULL DEFAULT 0;
