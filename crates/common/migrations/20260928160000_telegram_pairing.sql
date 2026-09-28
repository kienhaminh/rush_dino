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
