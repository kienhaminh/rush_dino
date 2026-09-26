-- Command tasks: bounded command work bound to a project conversation and one assistant run.
-- Project and conversation are recorded, not constrained: deleting either keeps the task's
-- history and ends its authority through the live binding check.
CREATE TABLE command_tasks (
  id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  project_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL,
  run_id TEXT NOT NULL UNIQUE,
  admitted_by TEXT NOT NULL CHECK (admitted_by IN ('operator', 'broker')),
  objective TEXT NOT NULL,
  mode TEXT NOT NULL CHECK (mode IN ('reasoning', 'observe', 'auto')),
  checks TEXT NOT NULL DEFAULT '[]',
  candidates TEXT NOT NULL DEFAULT '[]',
  state TEXT NOT NULL CHECK (state IN ('running', 'cancelled', 'expired')),
  version INTEGER NOT NULL DEFAULT 1,
  max_admissions INTEGER NOT NULL CHECK (max_admissions > 0),
  admissions_used INTEGER NOT NULL DEFAULT 0 CHECK (admissions_used >= 0 AND admissions_used <= max_admissions),
  deadline_at TEXT NOT NULL,
  catalog_version INTEGER NOT NULL,
  catalog_hash TEXT NOT NULL,
  epoch_id TEXT REFERENCES prompt_epochs(id),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_command_tasks_project ON command_tasks(project_id, created_at);
