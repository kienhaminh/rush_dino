-- Immutable filesystem evidence registered in the same transaction as its result.
CREATE TABLE IF NOT EXISTS orchestration_result_archives (
    invocation_id TEXT PRIMARY KEY NOT NULL,
    archive_id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK(kind IN ('probe','planning')),
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    payload_digest TEXT NOT NULL CHECK(length(payload_digest) = 64),
    process_identity_json TEXT NOT NULL,
    registered_at TEXT NOT NULL,
    FOREIGN KEY(invocation_id) REFERENCES orchestration_invocations(invocation_id) ON DELETE RESTRICT,
    FOREIGN KEY(owner_id,work_id) REFERENCES orchestration_works(owner_id,work_id) ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS orchestration_result_archives_work
    ON orchestration_result_archives(owner_id,work_id,registered_at);

CREATE TRIGGER IF NOT EXISTS orchestration_result_archives_immutable
BEFORE UPDATE ON orchestration_result_archives
BEGIN SELECT RAISE(ABORT,'result archive registration is immutable'); END;

CREATE TRIGGER IF NOT EXISTS orchestration_result_archives_durable
BEFORE DELETE ON orchestration_result_archives
BEGIN SELECT RAISE(ABORT,'result archive registration is durable'); END;
