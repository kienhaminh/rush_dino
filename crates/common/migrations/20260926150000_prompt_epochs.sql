-- Content-addressed prompt snapshots; identical content shares one row.
CREATE TABLE prompt_epochs (
  id TEXT PRIMARY KEY,
  digest TEXT NOT NULL UNIQUE,
  layers_json TEXT NOT NULL,
  agents_json TEXT NOT NULL,
  tool_digest TEXT NOT NULL,
  created_at TEXT NOT NULL
);
