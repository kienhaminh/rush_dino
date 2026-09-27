-- Task grants and credentials; only a SHA-256 digest of the token is stored.
CREATE TABLE command_task_grants (
  task_id TEXT PRIMARY KEY NOT NULL REFERENCES command_tasks(id) ON DELETE CASCADE,
  capabilities TEXT NOT NULL,
  version INTEGER NOT NULL DEFAULT 1,
  token_digest TEXT UNIQUE,
  token_version INTEGER NOT NULL DEFAULT 0,
  expires_at TEXT NOT NULL,
  revoked_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
