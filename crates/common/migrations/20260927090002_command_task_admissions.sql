-- Initial task admissions: one per authenticated principal and request ID.
CREATE TABLE command_task_admissions (
  principal TEXT NOT NULL,
  request_id TEXT NOT NULL,
  payload_digest TEXT NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  run_id TEXT NOT NULL,
  receipt TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (principal, request_id)
);
