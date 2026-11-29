-- ADR 0010: steering is durable user input in the same run, never a queued run.
ALTER TABLE runtime_runs ADD COLUMN steering_closed INTEGER NOT NULL DEFAULT 0;

CREATE TABLE run_steering (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    UNIQUE(run_id, request_id)
);
