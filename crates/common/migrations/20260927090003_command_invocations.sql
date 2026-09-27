-- Command invocation receipts within a task.
CREATE TABLE command_invocations (
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  request_id TEXT NOT NULL,
  invocation_id TEXT NOT NULL UNIQUE,
  command_id TEXT NOT NULL,
  contract_version INTEGER NOT NULL,
  payload_digest TEXT NOT NULL,
  principal TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('admitted', 'settled')),
  result TEXT,
  created_at TEXT NOT NULL,
  settled_at TEXT,
  PRIMARY KEY (task_id, request_id)
);
