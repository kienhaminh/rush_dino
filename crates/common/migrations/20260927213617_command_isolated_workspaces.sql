-- Runtime-owned workspaces a task isolated from a project folder; only the task
-- that created one can resolve it.
CREATE TABLE command_isolated_workspaces (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  project_id TEXT NOT NULL,
  source_workspace_id TEXT NOT NULL,
  base_snapshot_id TEXT NOT NULL REFERENCES command_workspace_snapshots(id),
  root TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_command_isolated_workspaces_task ON command_isolated_workspaces(task_id);
