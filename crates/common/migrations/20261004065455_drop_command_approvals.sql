-- Command tasks run without waiting for an operator approval (ADR 0016). Nothing writes or reads
-- command approvals or a grant's approval rule any more. The `awaiting_approval` value stays in
-- the command task state check; nothing sets it.
DROP TRIGGER command_events_approval_created;
DROP TRIGGER command_events_approval_changed;
DROP TABLE command_approvals;
ALTER TABLE command_task_grants DROP COLUMN approval_required;
