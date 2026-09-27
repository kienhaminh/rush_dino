-- Command tasks take the execution lifecycle states. SQLite cannot alter a
-- CHECK, so the table is rebuilt with its rows, columns and index. Dropping
-- it cascades away the task grants, so they are copied and restored; the
-- other references are checked at commit, once the rows are back.
PRAGMA defer_foreign_keys = ON;
CREATE TABLE command_task_grants_rows AS SELECT * FROM command_task_grants;
CREATE TABLE command_tasks_rows AS SELECT * FROM command_tasks;
DROP TABLE command_tasks;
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
  state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'awaiting_approval', 'awaiting_agent', 'verifying',
    'cancel_requested', 'succeeded', 'failed', 'cancelled', 'expired', 'unknown')),
  version INTEGER NOT NULL DEFAULT 1,
  max_admissions INTEGER NOT NULL CHECK (max_admissions > 0),
  admissions_used INTEGER NOT NULL DEFAULT 0 CHECK (admissions_used >= 0 AND admissions_used <= max_admissions),
  deadline_at TEXT NOT NULL,
  catalog_version INTEGER NOT NULL,
  catalog_hash TEXT NOT NULL,
  epoch_id TEXT REFERENCES prompt_epochs(id),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  interrupted_at TEXT
);
INSERT INTO command_tasks (id, owner_id, project_id, conversation_id, run_id, admitted_by, objective, mode, checks,
  candidates, state, version, max_admissions, admissions_used, deadline_at, catalog_version,
  catalog_hash, epoch_id, created_at, updated_at, interrupted_at)
SELECT id, owner_id, project_id, conversation_id, run_id, admitted_by, objective, mode, checks,
  candidates, state, version, max_admissions, admissions_used, deadline_at, catalog_version,
  catalog_hash, epoch_id, created_at, updated_at, interrupted_at
FROM command_tasks_rows;
INSERT INTO command_task_grants SELECT * FROM command_task_grants_rows;
DROP TABLE command_tasks_rows;
DROP TABLE command_task_grants_rows;
CREATE INDEX idx_command_tasks_project ON command_tasks(project_id, created_at);
