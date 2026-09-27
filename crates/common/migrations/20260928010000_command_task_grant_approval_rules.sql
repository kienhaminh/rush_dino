-- Capabilities of a task grant whose every non-observation use waits for an operator approval.
ALTER TABLE command_task_grants ADD COLUMN approval_required TEXT NOT NULL DEFAULT '[]';
