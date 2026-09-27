-- Provenance of diff artifacts: which workspace and base each one compares.
CREATE TABLE command_workspace_diffs (
  artifact_id TEXT PRIMARY KEY NOT NULL REFERENCES command_artifacts(id),
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  workspace_id TEXT NOT NULL,
  base_kind TEXT NOT NULL CHECK (base_kind IN ('head', 'snapshot')),
  base_snapshot_id TEXT REFERENCES command_workspace_snapshots(id),
  base_commit TEXT,
  created_at TEXT NOT NULL
);
