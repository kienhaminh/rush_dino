-- Persist post-turn Knowledge extraction alongside the messages it processes.
CREATE TABLE kg_ingestion_queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  origin_trace_id TEXT NOT NULL,
  message_id TEXT NOT NULL UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
  project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
  attempts INTEGER NOT NULL DEFAULT 0,
  retry_at INTEGER NOT NULL DEFAULT 0
);
