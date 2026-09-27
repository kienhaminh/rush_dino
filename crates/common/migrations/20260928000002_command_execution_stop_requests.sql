-- When and why a stop was requested, the caller's note, and the
-- Supervisor's termination evidence once it settles.
ALTER TABLE command_executions ADD COLUMN stop_requested_at TEXT;
ALTER TABLE command_executions ADD COLUMN stop_detail TEXT;
ALTER TABLE command_executions ADD COLUMN stop_evidence TEXT;
