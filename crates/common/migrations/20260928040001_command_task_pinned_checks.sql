-- Check definitions are pinned at admission with their digest and criteria
-- version; nothing rewrites them afterwards.
ALTER TABLE command_tasks ADD COLUMN checks_sha256 TEXT;
ALTER TABLE command_tasks ADD COLUMN criteria_version INTEGER NOT NULL DEFAULT 1;
CREATE TRIGGER command_tasks_checks_pinned BEFORE UPDATE OF checks, checks_sha256, criteria_version ON command_tasks
BEGIN
  SELECT RAISE(ABORT, 'pinned task checks are immutable');
END;
