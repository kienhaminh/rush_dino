-- Persist approval requests, their continuation checkpoints, and their decisions across restarts.
CREATE TABLE approval_checkpoints (
  run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
  request_id TEXT NOT NULL UNIQUE,
  checkpoint_json TEXT NOT NULL,
  request_json TEXT NOT NULL,
  answer_json TEXT,
  state TEXT NOT NULL CHECK (state IN ('pending', 'answered', 'claimed'))
);
