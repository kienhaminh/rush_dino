-- Host calls a script made, recorded before each is admitted and settled
-- with its receipt, so a failure the script ignores stays visible.
CREATE TABLE command_script_calls (
  execution_id TEXT NOT NULL REFERENCES command_scripts(execution_id),
  sequence INTEGER NOT NULL CHECK (sequence > 0),
  request_id TEXT NOT NULL,
  command_id TEXT NOT NULL,
  status TEXT NOT NULL,
  error_code TEXT,
  invocation_id TEXT,
  child_execution_id TEXT,
  replayed INTEGER NOT NULL DEFAULT 0 CHECK (replayed IN (0, 1)),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  PRIMARY KEY (execution_id, sequence)
);
