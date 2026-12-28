-- Coordinator-only material. Never exposed by the Board views or a worker tool.
CREATE TABLE task_handoffs (
    task_id TEXT PRIMARY KEY REFERENCES tasks(task_id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    operator_message TEXT,
    draft TEXT
);
