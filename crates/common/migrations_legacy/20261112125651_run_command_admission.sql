-- Adds runtime-owned run.start reservations: an uncertain admission never authorizes retry.
CREATE TABLE runtime_run_command_admissions (
    logical_owner TEXT NOT NULL,
    request_id TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    run_id TEXT,
    receipt_json TEXT CHECK (receipt_json IS NULL OR json_valid(receipt_json)),
    created_at TEXT NOT NULL,
    completed_at TEXT,
    PRIMARY KEY (logical_owner, request_id),
    CHECK ((run_id IS NULL AND receipt_json IS NULL AND completed_at IS NULL)
        OR (run_id IS NOT NULL AND receipt_json IS NOT NULL AND completed_at IS NOT NULL))
);

-- No run foreign key: deleting a Run must not make its request safe to enqueue again.
CREATE TRIGGER runtime_run_command_admission_immutable
BEFORE UPDATE ON runtime_run_command_admissions
WHEN OLD.receipt_json IS NOT NULL
    OR NEW.logical_owner != OLD.logical_owner
    OR NEW.request_id != OLD.request_id
    OR NEW.payload_digest != OLD.payload_digest
BEGIN
    SELECT RAISE(ABORT, 'run command admission is immutable');
END;
