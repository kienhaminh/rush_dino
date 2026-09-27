-- Immutable task artifacts. Bytes live in a content-addressed store; each row is one
-- task's authorization to them, so deduplication never shares access.
CREATE TABLE command_artifacts (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  project_id TEXT NOT NULL,
  invocation_id TEXT NOT NULL,
  producer TEXT NOT NULL,
  sha256 TEXT NOT NULL,
  size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
  mime_type TEXT NOT NULL,
  encoding TEXT NOT NULL CHECK (encoding IN ('utf8', 'base64')),
  display_name TEXT,
  redacted INTEGER NOT NULL DEFAULT 0 CHECK (redacted IN (0, 1)),
  state TEXT NOT NULL DEFAULT 'live' CHECK (state IN ('live', 'expired')),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  expired_at TEXT
);
CREATE INDEX idx_command_artifacts_task ON command_artifacts(task_id, state);
CREATE INDEX idx_command_artifacts_sha ON command_artifacts(sha256, state);
CREATE INDEX idx_command_artifacts_invocation ON command_artifacts(invocation_id);
