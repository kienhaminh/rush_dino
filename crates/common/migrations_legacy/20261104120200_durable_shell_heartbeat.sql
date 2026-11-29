-- Reject stale detached owners when restoring execution capabilities (ADR 0088).
ALTER TABLE durable_shells ADD COLUMN heartbeat INTEGER NOT NULL DEFAULT 0;
