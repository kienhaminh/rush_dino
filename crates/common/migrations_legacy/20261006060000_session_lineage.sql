ALTER TABLE conversations ADD COLUMN parent_id TEXT;
ALTER TABLE runtime_runs ADD COLUMN parent_session_id TEXT;
ALTER TABLE runtime_runs ADD COLUMN parent_run_id TEXT;

CREATE INDEX IF NOT EXISTS idx_conversations_parent_id ON conversations(parent_id);
CREATE INDEX IF NOT EXISTS idx_runtime_runs_parent_session ON runtime_runs(parent_session_id);
CREATE INDEX IF NOT EXISTS idx_runtime_runs_parent_run ON runtime_runs(parent_run_id);
