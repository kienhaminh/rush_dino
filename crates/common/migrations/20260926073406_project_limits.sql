CREATE TABLE project_limits (
  project_id TEXT PRIMARY KEY NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  daily_usd REAL CHECK (daily_usd IS NULL OR daily_usd >= 0),
  daily_tokens INTEGER CHECK (daily_tokens IS NULL OR daily_tokens >= 0),
  updated_at TEXT NOT NULL
);
