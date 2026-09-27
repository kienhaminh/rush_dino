-- One integration of a recorded diff into a project folder, journaled before
-- its first write.
CREATE TABLE command_workspace_integrations (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  request_id TEXT NOT NULL,
  invocation_id TEXT NOT NULL,
  workspace_id TEXT NOT NULL,
  target_workspace_id TEXT NOT NULL,
  base_snapshot_id TEXT NOT NULL REFERENCES command_workspace_snapshots(id),
  diff_artifact_id TEXT NOT NULL REFERENCES command_workspace_diffs(artifact_id),
  state TEXT NOT NULL CHECK (state IN ('applying', 'integrated', 'conflicts', 'stopped', 'interrupted')),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (task_id, request_id)
);
