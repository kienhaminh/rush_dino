-- Durable ownership and admission records for the orchestration pilot.
-- These tables deliberately do not cascade from legacy conversations/templates.
CREATE TABLE IF NOT EXISTS orchestration_works (
    work_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    command_id TEXT NOT NULL,
    request TEXT NOT NULL,
    objective TEXT,
    criteria_json TEXT NOT NULL,
    workspace_profile_id TEXT NOT NULL,
    base_ref TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    scope_profile_id TEXT NOT NULL,
    budget_profile_id TEXT NOT NULL,
    conversation_id TEXT,
    policy_snapshot_json TEXT NOT NULL,
    budget_limits_json TEXT NOT NULL,
    deadline_at TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN (
        'queued', 'waiting_for_connection', 'planning', 'executing', 'verifying',
        'waiting_for_input', 'cancelling', 'unknown', 'completed', 'failed', 'cancelled'
    )),
    reason TEXT NOT NULL,
    work_version INTEGER NOT NULL CHECK (work_version > 0),
    event_cursor INTEGER NOT NULL CHECK (event_cursor > 0),
    run_id TEXT,
    revision_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (owner_id, work_id)
);

CREATE INDEX IF NOT EXISTS orchestration_works_owner_created
    ON orchestration_works(owner_id, created_at DESC, work_id);

-- Admission snapshots and receipt/event evidence are immutable after insertion.
CREATE TRIGGER IF NOT EXISTS orchestration_works_snapshot_immutable
BEFORE UPDATE OF command_id, request, objective, criteria_json, workspace_profile_id,
    base_ref, base_commit, scope_profile_id, budget_profile_id, conversation_id,
    policy_snapshot_json, budget_limits_json, deadline_at
ON orchestration_works
BEGIN
    SELECT RAISE(ABORT, 'orchestration work admission snapshot is immutable');
END;

CREATE TABLE IF NOT EXISTS orchestration_command_receipts (
    receipt_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    command_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    canonicalization_version INTEGER NOT NULL CHECK (canonicalization_version > 0),
    payload_digest TEXT NOT NULL,
    verdict TEXT NOT NULL,
    response_json TEXT NOT NULL,
    committed_at TEXT NOT NULL,
    UNIQUE (owner_id, work_id, command_id),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS orchestration_receipts_owner_work
    ON orchestration_command_receipts(owner_id, work_id, committed_at);

CREATE TRIGGER IF NOT EXISTS orchestration_command_receipts_immutable_update
BEFORE UPDATE ON orchestration_command_receipts
BEGIN
    SELECT RAISE(ABORT, 'orchestration command receipts are immutable');
END;

CREATE TRIGGER IF NOT EXISTS orchestration_command_receipts_immutable_delete
BEFORE DELETE ON orchestration_command_receipts
BEGIN
    SELECT RAISE(ABORT, 'orchestration command receipts are durable');
END;

CREATE TABLE IF NOT EXISTS orchestration_events (
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    cursor INTEGER NOT NULL CHECK (cursor > 0),
    event_type TEXT NOT NULL,
    schema_version INTEGER NOT NULL CHECK (schema_version > 0),
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (work_id, cursor),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS orchestration_events_owner_cursor
    ON orchestration_events(owner_id, work_id, cursor);

CREATE TRIGGER IF NOT EXISTS orchestration_events_immutable_update
BEFORE UPDATE ON orchestration_events
BEGIN
    SELECT RAISE(ABORT, 'orchestration events are immutable');
END;

CREATE TRIGGER IF NOT EXISTS orchestration_events_immutable_delete
BEFORE DELETE ON orchestration_events
BEGIN
    SELECT RAISE(ABORT, 'orchestration events are durable');
END;

CREATE TABLE IF NOT EXISTS orchestration_budget_ledger (
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    reservation_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    planning INTEGER NOT NULL CHECK (planning IN (0, 1)),
    tokens_reserved INTEGER NOT NULL CHECK (tokens_reserved >= 0),
    estimated_cost_micro_usd INTEGER CHECK (estimated_cost_micro_usd IS NULL OR estimated_cost_micro_usd >= 0),
    process_slots INTEGER NOT NULL CHECK (process_slots >= 0),
    deadline_at TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('reserved', 'unknown', 'released', 'completed')),
    launched INTEGER CHECK (launched IS NULL OR launched IN (0, 1)),
    actual_tokens INTEGER CHECK (actual_tokens IS NULL OR actual_tokens >= 0),
    actual_cost_micro_usd INTEGER CHECK (actual_cost_micro_usd IS NULL OR actual_cost_micro_usd >= 0),
    usage_recorded_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (work_id, reservation_id),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS orchestration_budget_owner_work_status
    ON orchestration_budget_ledger(owner_id, work_id, status);

CREATE TRIGGER IF NOT EXISTS orchestration_budget_identity_immutable
BEFORE UPDATE OF owner_id, work_id, reservation_id, kind, planning, tokens_reserved,
    estimated_cost_micro_usd, process_slots, deadline_at, created_at
ON orchestration_budget_ledger
BEGIN
    SELECT RAISE(ABORT, 'orchestration reservation identity is immutable');
END;
