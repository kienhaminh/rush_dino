CREATE TABLE telegram_bot_state (
  bot_id INTEGER PRIMARY KEY,
  username TEXT NOT NULL,
  next_update_offset INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL
);

CREATE TABLE telegram_runtime_status (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  state TEXT NOT NULL,
  bot_id INTEGER,
  bot_username TEXT,
  token_fingerprint TEXT,
  last_error TEXT,
  updated_at TEXT NOT NULL
);

CREATE TRIGGER telegram_runtime_status_state_event
AFTER UPDATE OF state ON telegram_runtime_status
WHEN OLD.state IS NOT NEW.state
BEGIN
  INSERT INTO telegram_connection_events (bot_id, state, error_category, created_at)
  VALUES (
    COALESCE(NEW.bot_id, OLD.bot_id),
    NEW.state,
    CASE NEW.last_error
      WHEN 'Telegram rejected the bot credentials.' THEN 'telegram_authentication_failed'
      WHEN 'Telegram returned a polling conflict. Check for another poller or an active webhook.' THEN 'polling_conflict'
      WHEN 'Telegram rate limited a request; delivery will retry.' THEN 'telegram_rate_limited'
      WHEN 'Telegram returned an invalid bot identity.' THEN 'invalid_telegram_bot_identity'
      WHEN 'Telegram returned an invalid API response.' THEN 'invalid_telegram_response'
      WHEN 'The Telegram HTTP client could not be initialized.' THEN 'telegram_client_unavailable'
      WHEN 'Telegram could not be reached.' THEN 'telegram_unreachable'
      WHEN 'Telegram rejected the request.' THEN 'telegram_error'
      ELSE NULL
    END,
    NEW.updated_at
  );
END;

INSERT INTO telegram_runtime_status (id, state, updated_at)
VALUES (1, 'disabled', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE telegram_chat_bindings (
  bot_id INTEGER NOT NULL,
  chat_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  conversation_id TEXT NOT NULL UNIQUE REFERENCES conversations(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL,
  PRIMARY KEY (bot_id, chat_id)
);

CREATE TABLE telegram_updates (
  bot_id INTEGER NOT NULL,
  update_id INTEGER NOT NULL,
  chat_id INTEGER,
  user_id INTEGER,
  message_id INTEGER,
  text TEXT,
  conversation_id TEXT,
  state TEXT NOT NULL,
  run_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  chat_type TEXT,
  chat_title TEXT,
  message_date INTEGER,
  message_thread_id INTEGER,
  author_display_name TEXT,
  author_username TEXT,
  reply_to_message_id INTEGER,
  reply_to_author_id INTEGER,
  reply_to_author_display_name TEXT,
  reply_to_author_username TEXT,
  reply_to_text TEXT,
  entities_json TEXT,
  direct_addressed INTEGER NOT NULL DEFAULT 0,
  response_reason TEXT,
  dispatched_at TEXT,
  completed_at TEXT,
  PRIMARY KEY (bot_id, update_id)
);

CREATE INDEX idx_telegram_updates_state
  ON telegram_updates(bot_id, state, update_id);

CREATE INDEX idx_telegram_updates_created_at
  ON telegram_updates(created_at);

CREATE INDEX idx_telegram_updates_conversation_created_at
  ON telegram_updates(conversation_id, created_at DESC);

CREATE TABLE telegram_outbox (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  bot_id INTEGER NOT NULL,
  chat_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  update_id INTEGER,
  kind TEXT NOT NULL,
  chunk_index INTEGER NOT NULL,
  text TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending',
  attempts INTEGER NOT NULL DEFAULT 0,
  next_attempt_at TEXT NOT NULL,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  message_thread_id INTEGER,
  reply_to_message_id INTEGER,
  is_proactive INTEGER NOT NULL DEFAULT 0,
  sent_at TEXT,
  UNIQUE (bot_id, update_id, kind, chunk_index)
);

CREATE INDEX idx_telegram_outbox_due
  ON telegram_outbox(state, bot_id, chat_id, sequence, next_attempt_at);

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

CREATE TABLE telegram_pairing_sessions (
  id TEXT PRIMARY KEY,
  code_hash TEXT NOT NULL UNIQUE,
  connection_fingerprint TEXT NOT NULL,
  bot_id INTEGER NOT NULL,
  bot_username TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending','paired','expired','cancelled')),
  paired_user_id INTEGER,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_telegram_pairing_sessions_connection
  ON telegram_pairing_sessions(connection_fingerprint, created_at DESC);

CREATE UNIQUE INDEX idx_telegram_pairing_one_pending
  ON telegram_pairing_sessions(state) WHERE state='pending';

CREATE TABLE telegram_paired_users (
  connection_fingerprint TEXT NOT NULL,
  bot_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  display_name TEXT NOT NULL,
  username TEXT,
  paired_at TEXT NOT NULL,
  PRIMARY KEY (connection_fingerprint, bot_id, user_id)
);

CREATE INDEX idx_telegram_paired_users_user
  ON telegram_paired_users(connection_fingerprint, user_id);

CREATE TABLE telegram_connection_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  bot_id INTEGER,
  state TEXT NOT NULL,
  error_category TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_telegram_connection_events_created_at
  ON telegram_connection_events(created_at);
