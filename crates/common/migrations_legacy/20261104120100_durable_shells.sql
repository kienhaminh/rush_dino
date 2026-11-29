-- Keep a shell owner and its revocable caller digest across server replacement (ADR 0088).
CREATE TABLE durable_shells (
 id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
 caller_json TEXT NOT NULL, token_digest BLOB NOT NULL,
 spec_json TEXT NOT NULL, checkpoint_json TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('starting','running','done')),
 result_json TEXT, pid INTEGER
);
