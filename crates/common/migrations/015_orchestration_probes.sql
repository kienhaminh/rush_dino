-- Shared bounded invocation journal. Only harmless fake probes are enabled in T05.
CREATE TABLE IF NOT EXISTS orchestration_invocations (
    invocation_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    command_id TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    class TEXT NOT NULL,
    task TEXT NOT NULL,
    context_fingerprint TEXT NOT NULL,
    requested_model TEXT,
    state TEXT NOT NULL CHECK(state IN ('launch_intent','running','completed','no_launch','unknown')),
    process_id INTEGER,
    process_token TEXT,
    result_json TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    UNIQUE(owner_id, work_id, command_id),
    FOREIGN KEY(owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT,
    FOREIGN KEY(work_id, invocation_id) REFERENCES orchestration_budget_ledger(work_id,reservation_id) ON DELETE RESTRICT
);
CREATE INDEX IF NOT EXISTS orchestration_invocation_evidence
    ON orchestration_invocations(owner_id, connection_id, context_fingerprint, task, created_at);
CREATE TRIGGER IF NOT EXISTS orchestration_invocation_binding_immutable
BEFORE UPDATE OF invocation_id,owner_id,work_id,command_id,connection_id,class,task,
 context_fingerprint,requested_model,created_at,expires_at ON orchestration_invocations
BEGIN SELECT RAISE(ABORT,'invocation binding is immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_invocation_result_immutable
BEFORE UPDATE OF result_json ON orchestration_invocations WHEN OLD.result_json IS NOT NULL
BEGIN SELECT RAISE(ABORT,'invocation result is immutable'); END;
-- Setup probes use the same ledger via a durable accounting-only Work, never a fresh counter.
CREATE TABLE IF NOT EXISTS orchestration_probe_setups (
    owner_id TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    work_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY(owner_id, connection_id),
    FOREIGN KEY(owner_id,work_id) REFERENCES orchestration_works(owner_id,work_id) ON DELETE RESTRICT
);

CREATE TRIGGER IF NOT EXISTS orchestration_invocations_durable
BEFORE DELETE ON orchestration_invocations
BEGIN SELECT RAISE(ABORT,'invocations are durable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_probe_setups_immutable
BEFORE UPDATE ON orchestration_probe_setups
BEGIN SELECT RAISE(ABORT,'setup budget identity is immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_probe_setups_durable
BEFORE DELETE ON orchestration_probe_setups
BEGIN SELECT RAISE(ABORT,'setup budget identity is durable'); END;
