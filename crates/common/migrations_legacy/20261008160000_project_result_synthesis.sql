-- Internal completion input; historical delivered receipts are not replayed.
CREATE TABLE project_result_synthesis (
  project_run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  input_text TEXT NOT NULL,
  synthesis_run_id TEXT UNIQUE REFERENCES runtime_runs(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL
);
