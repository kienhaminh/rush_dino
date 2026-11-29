ALTER TABLE tasks ADD COLUMN workflow_selection TEXT NOT NULL DEFAULT 'auto'
  CHECK (workflow_selection IN ('auto','pinned','adaptive'));

CREATE TABLE process_approvals (
    owner_id TEXT NOT NULL,
    process_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    approved_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, process_id, version),
    FOREIGN KEY (owner_id, process_id, version)
      REFERENCES process_revisions(owner_id, process_id, version) ON DELETE RESTRICT
);
CREATE TRIGGER process_approvals_immutable BEFORE UPDATE ON process_approvals
BEGIN SELECT RAISE(ABORT, 'Workflow approvals are immutable'); END;
CREATE TRIGGER process_approvals_durable BEFORE DELETE ON process_approvals
BEGIN SELECT RAISE(ABORT, 'Workflow approvals are durable'); END;

CREATE TABLE task_script_batches (
    phase_id TEXT NOT NULL REFERENCES task_phases(phase_id) ON DELETE RESTRICT,
    owner_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
    workflow_id TEXT NOT NULL UNIQUE,
    graph_json TEXT NOT NULL CHECK (json_valid(graph_json)),
    created_at TEXT NOT NULL,
    PRIMARY KEY (phase_id, ordinal),
    FOREIGN KEY (owner_id,task_id) REFERENCES tasks(owner_id,task_id) ON DELETE RESTRICT
);
CREATE TRIGGER task_script_batches_immutable BEFORE UPDATE ON task_script_batches
BEGIN SELECT RAISE(ABORT, 'Script batch plans are immutable'); END;
CREATE TRIGGER task_script_batches_durable BEFORE DELETE ON task_script_batches
BEGIN SELECT RAISE(ABORT, 'Script batch plans are durable'); END;

CREATE TABLE task_script_plans (
    call_id TEXT PRIMARY KEY,
    phase_id TEXT NOT NULL REFERENCES task_phases(phase_id) ON DELETE RESTRICT,
    request_json TEXT NOT NULL CHECK(json_valid(request_json)),
    response_text TEXT,
    planned_tokens INTEGER NOT NULL CHECK(planned_tokens>=0),
    state TEXT NOT NULL CHECK(state IN ('planning','completed','needs_attention')),
    created_at TEXT NOT NULL
);
CREATE TRIGGER task_script_plans_identity_immutable
BEFORE UPDATE OF call_id,phase_id,request_json,planned_tokens,created_at ON task_script_plans
BEGIN SELECT RAISE(ABORT, 'Script planning identity is immutable'); END;
CREATE TRIGGER task_script_plans_durable BEFORE DELETE ON task_script_plans
BEGIN SELECT RAISE(ABORT, 'Script planning evidence is durable'); END;
