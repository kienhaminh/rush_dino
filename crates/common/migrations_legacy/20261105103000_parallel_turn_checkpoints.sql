-- One durable call chain per recoverable turn, and one approval request per
-- suspended command, so parallel delegations survive restart (ADR 0093).
-- A shell row written before launch is the record that an in-flight shell
-- must not vanish when the turn has no checkpoint.

CREATE TABLE turn_checkpoints (
  run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
  checkpoint_json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE approval_requests (
  request_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
  request_json TEXT NOT NULL,
  answer_json TEXT,
  checkpoint_json TEXT NOT NULL,
  call_path TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'answered', 'claimed'))
);

CREATE INDEX idx_approval_requests_run_state ON approval_requests(run_id, state);

CREATE TABLE shell_inflight (
  id TEXT PRIMARY KEY,
  run_id TEXT,
  conversation_id TEXT,
  command TEXT NOT NULL,
  cwd TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('running', 'unknown', 'done')),
  created_at TEXT NOT NULL
);

INSERT INTO turn_checkpoints (run_id, checkpoint_json, updated_at)
SELECT run_id, checkpoint_json, '1970-01-01T00:00:00Z' FROM approval_checkpoints;

INSERT INTO approval_requests (
  request_id, run_id, request_json, answer_json, checkpoint_json, call_path, state
)
SELECT request_id, run_id, request_json, answer_json, checkpoint_json,
       COALESCE(json_extract(checkpoint_json, '$.active_call'), ''),
       state
FROM approval_checkpoints;
