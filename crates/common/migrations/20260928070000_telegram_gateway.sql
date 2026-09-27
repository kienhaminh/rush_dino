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
  PRIMARY KEY (bot_id, update_id)
);
CREATE INDEX idx_telegram_updates_state
  ON telegram_updates(bot_id, state, update_id);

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
  UNIQUE (bot_id, update_id, kind, chunk_index)
);
CREATE INDEX idx_telegram_outbox_due
  ON telegram_outbox(state, bot_id, chat_id, sequence, next_attempt_at);
