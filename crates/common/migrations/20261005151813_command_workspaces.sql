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

CREATE TABLE command_workspace_diffs (
  artifact_id TEXT PRIMARY KEY NOT NULL REFERENCES command_artifacts(id),
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  workspace_id TEXT NOT NULL,
  base_kind TEXT NOT NULL CHECK (base_kind IN ('head', 'snapshot')),
  base_snapshot_id TEXT REFERENCES command_workspace_snapshots(id),
  base_commit TEXT,
  created_at TEXT NOT NULL,
  files TEXT
);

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

CREATE TABLE command_workspace_integration_files (
  integration_id TEXT NOT NULL REFERENCES command_workspace_integrations(id),
  seq INTEGER NOT NULL,
  path TEXT NOT NULL,
  change TEXT NOT NULL CHECK (change IN ('added', 'modified', 'deleted')),
  base_digest TEXT,
  new_digest TEXT,
  state TEXT NOT NULL CHECK (state IN (
    'pending', 'applying', 'applied', 'already_applied', 'conflict', 'not_applied', 'unknown'
  )),
  phase TEXT CHECK (phase IN ('preflight', 'apply')),
  reason TEXT,
  current_digest TEXT,
  created_dirs TEXT NOT NULL DEFAULT '[]',
  updated_at TEXT NOT NULL,
  PRIMARY KEY (integration_id, seq)
);
