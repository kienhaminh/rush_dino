-- Fixture planning attempts, their resume bindings and admitted immutable revisions/runs.
-- Launch/process evidence stays in orchestration_invocations (class 'planning').

-- The exact connection/context/evidence a resume validated. Dispatch launches only this binding.
CREATE TABLE IF NOT EXISTS orchestration_work_bindings (
    binding_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    command_id TEXT NOT NULL,
    task TEXT NOT NULL CHECK (task = 'planner'),
    connection_id TEXT NOT NULL,
    context_fingerprint TEXT NOT NULL,
    evidence_ids_json TEXT NOT NULL,
    requested_model TEXT,
    created_at TEXT NOT NULL,
    UNIQUE (owner_id, work_id, command_id),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT
);
CREATE INDEX IF NOT EXISTS orchestration_work_bindings_latest
    ON orchestration_work_bindings(owner_id, work_id, created_at);
CREATE TRIGGER IF NOT EXISTS orchestration_work_bindings_immutable
BEFORE UPDATE ON orchestration_work_bindings
BEGIN SELECT RAISE(ABORT, 'work binding is immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_work_bindings_durable
BEFORE DELETE ON orchestration_work_bindings
BEGIN SELECT RAISE(ABORT, 'work binding is durable'); END;

-- One accounted planner launch. attempt_id is also its invocation and reservation ID.
CREATE TABLE IF NOT EXISTS orchestration_planning_attempts (
    attempt_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    repair_of TEXT,
    binding_id TEXT NOT NULL,
    base_revision_id TEXT,
    connection_id TEXT NOT NULL,
    context_fingerprint TEXT NOT NULL,
    requested_model TEXT,
    synthetic INTEGER NOT NULL CHECK (synthetic IN (0, 1)),
    token_limit INTEGER NOT NULL CHECK (token_limit > 0),
    input_json TEXT NOT NULL,
    input_digest TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN (
        'pending', 'plan_admitted', 'plan_rejected', 'plan_stale', 'failed', 'no_launch', 'unknown'
    )),
    outcome_code TEXT,
    diagnostics_json TEXT,
    proposal_digest TEXT,
    effective_model TEXT,
    revision_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (work_id, ordinal),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT,
    FOREIGN KEY (attempt_id) REFERENCES orchestration_invocations(invocation_id) ON DELETE RESTRICT,
    FOREIGN KEY (binding_id) REFERENCES orchestration_work_bindings(binding_id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS orchestration_planning_attempt_binding_immutable
BEFORE UPDATE OF attempt_id, owner_id, work_id, ordinal, repair_of, binding_id, base_revision_id,
    connection_id, context_fingerprint, requested_model, synthetic, token_limit, input_json,
    input_digest, created_at
ON orchestration_planning_attempts
BEGIN SELECT RAISE(ABORT, 'planning attempt binding is immutable'); END;
-- Only pending (and unresolved unknown, for later reconciliation) outcomes may change.
CREATE TRIGGER IF NOT EXISTS orchestration_planning_attempt_outcome_immutable
BEFORE UPDATE ON orchestration_planning_attempts
WHEN OLD.state NOT IN ('pending', 'unknown')
BEGIN SELECT RAISE(ABORT, 'planning attempt outcome is immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_planning_attempts_durable
BEFORE DELETE ON orchestration_planning_attempts
BEGIN SELECT RAISE(ABORT, 'planning attempts are durable'); END;

-- Full immutable plan and admission inputs; execution never reconstructs them from mutable rows.
CREATE TABLE IF NOT EXISTS orchestration_revisions (
    revision_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    parent_revision_id TEXT,
    planner_attempt_id TEXT NOT NULL UNIQUE,
    plan_schema_version INTEGER NOT NULL CHECK (plan_schema_version = 1),
    plan_digest TEXT NOT NULL,
    plan_json TEXT NOT NULL,
    request TEXT NOT NULL,
    objective TEXT,
    criteria_json TEXT NOT NULL,
    policy_snapshot_json TEXT NOT NULL,
    requirement_digest TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    context_fingerprint TEXT NOT NULL,
    evidence_ids_json TEXT NOT NULL,
    requested_model TEXT,
    effective_model TEXT,
    synthetic INTEGER NOT NULL CHECK (synthetic IN (0, 1)),
    creation_reason TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (work_id, ordinal),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT,
    FOREIGN KEY (planner_attempt_id) REFERENCES orchestration_planning_attempts(attempt_id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS orchestration_revisions_immutable
BEFORE UPDATE ON orchestration_revisions
BEGIN SELECT RAISE(ABORT, 'workflow revisions are immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_revisions_durable
BEFORE DELETE ON orchestration_revisions
BEGIN SELECT RAISE(ABORT, 'workflow revisions are durable'); END;

-- One generation per admitted revision. Execution states arrive with later slices.
CREATE TABLE IF NOT EXISTS orchestration_runs (
    run_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    revision_id TEXT NOT NULL UNIQUE,
    generation INTEGER NOT NULL CHECK (generation > 0),
    state TEXT NOT NULL CHECK (state IN (
        'scheduled', 'executing', 'verifying', 'cancelling', 'unknown', 'completed', 'failed', 'cancelled'
    )),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (work_id, generation),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id) ON DELETE RESTRICT,
    FOREIGN KEY (revision_id) REFERENCES orchestration_revisions(revision_id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS orchestration_runs_identity_immutable
BEFORE UPDATE OF run_id, owner_id, work_id, revision_id, generation, created_at
ON orchestration_runs
BEGIN SELECT RAISE(ABORT, 'run identity is immutable'); END;
CREATE TRIGGER IF NOT EXISTS orchestration_runs_durable
BEFORE DELETE ON orchestration_runs
BEGIN SELECT RAISE(ABORT, 'runs are durable'); END;
