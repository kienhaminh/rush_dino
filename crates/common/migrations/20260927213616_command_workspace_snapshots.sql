-- Immutable base snapshots of a task's workspace: the manifest of every file the
-- isolated copy starts from, with its source (HEAD or a selected uncommitted change).
CREATE TABLE command_workspace_snapshots (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  project_id TEXT NOT NULL,
  source_workspace_id TEXT NOT NULL,
  head_commit TEXT,
  manifest TEXT NOT NULL,
  manifest_sha256 TEXT NOT NULL,
  manifest_artifact_id TEXT NOT NULL REFERENCES command_artifacts(id),
  entries INTEGER NOT NULL CHECK (entries >= 0),
  size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
  created_at TEXT NOT NULL
);
CREATE INDEX idx_command_workspace_snapshots_task ON command_workspace_snapshots(task_id);
CREATE TRIGGER command_workspace_snapshots_immutable BEFORE UPDATE ON command_workspace_snapshots
BEGIN
  SELECT RAISE(ABORT, 'workspace snapshots are immutable');
END;
