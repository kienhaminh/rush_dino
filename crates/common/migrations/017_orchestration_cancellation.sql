-- Work-wide cancel fence and the cleanup it schedules. The fence row is the durable
-- launch barrier: once committed, no new intent or spawn may proceed for the Work.
-- A user cancel ends cancelled; a system fence for an expired deadline ends failed.
CREATE TABLE IF NOT EXISTS orchestration_cancellations (
    owner_id TEXT NOT NULL,
    work_id TEXT PRIMARY KEY NOT NULL,
    command_id TEXT,
    kind TEXT NOT NULL CHECK (kind IN ('user', 'policy_revoked', 'deadline_expired')),
    reason TEXT NOT NULL,
    cleanup_state TEXT NOT NULL CHECK (cleanup_state IN ('pending', 'completed', 'unknown')),
    outcome_code TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK ((kind = 'user') = (command_id IS NOT NULL)),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS orchestration_cancellation_identity_immutable
BEFORE UPDATE OF owner_id, work_id, command_id, kind, reason, created_at
ON orchestration_cancellations
BEGIN SELECT RAISE(ABORT, 'cancel fence identity is immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_cancellations_durable
BEFORE DELETE ON orchestration_cancellations
BEGIN SELECT RAISE(ABORT, 'cancel fences are durable'); END;

-- OS start time of the recorded child, captured before it can be reaped. Together with
-- the PID it proves ownership after restart; a mismatch is never signaled.
ALTER TABLE orchestration_invocations ADD COLUMN process_start_marker TEXT;
CREATE TRIGGER IF NOT EXISTS orchestration_invocation_start_marker_immutable
BEFORE UPDATE OF process_start_marker ON orchestration_invocations
WHEN OLD.process_start_marker IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'process start marker is immutable'); END;
