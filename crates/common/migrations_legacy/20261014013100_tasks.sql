-- Incoming requests route through bounded, durable phase plans over existing Workflows.
CREATE TABLE tasks (
    task_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    create_command_id TEXT NOT NULL,
    create_payload_digest TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 0),
    title TEXT NOT NULL,
    request TEXT NOT NULL,
    criteria_json TEXT NOT NULL CHECK (json_valid(criteria_json)),
    -- Retain the historical identifier after a completed/cancelled Task's Project is removed.
    project_id TEXT NOT NULL,
    preferred_process_id TEXT,
    state TEXT NOT NULL CHECK (state IN (
      'draft', 'planning', 'running', 'needs_attention', 'completed', 'cancelling', 'cancelled'
    )),
    reason TEXT,
    result TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (owner_id, task_id),
    UNIQUE (owner_id, create_command_id)
);

CREATE INDEX idx_tasks_owner_project_updated
  ON tasks(owner_id, project_id, updated_at DESC, task_id);

CREATE INDEX idx_tasks_active_owner_id ON tasks(owner_id, task_id)
  WHERE state IN ('planning', 'running', 'cancelling');

CREATE TABLE task_command_receipts (
    owner_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    command_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    response_json TEXT NOT NULL CHECK (json_valid(response_json)),
    created_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, task_id, command_id),
    FOREIGN KEY (owner_id, task_id) REFERENCES tasks(owner_id, task_id) ON DELETE RESTRICT
);

CREATE TRIGGER task_command_receipts_immutable BEFORE UPDATE ON task_command_receipts
BEGIN SELECT RAISE(ABORT, 'Task command receipts are immutable'); END;

CREATE TRIGGER task_command_receipts_durable BEFORE DELETE ON task_command_receipts
BEGIN SELECT RAISE(ABORT, 'Task command receipts are durable'); END;

CREATE TABLE task_phases (
    phase_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
    process_snapshot_json TEXT CHECK (process_snapshot_json IS NULL OR json_valid(process_snapshot_json)),
    catalog_snapshot_json TEXT CHECK (catalog_snapshot_json IS NULL OR json_valid(catalog_snapshot_json)),
    planning_input_json TEXT CHECK (planning_input_json IS NULL OR json_valid(planning_input_json)),
    graph_json TEXT CHECK (graph_json IS NULL OR json_valid(graph_json)),
    workflow_id TEXT UNIQUE,
    estimated_tokens INTEGER NOT NULL DEFAULT 0 CHECK (estimated_tokens >= 0),
    state TEXT NOT NULL CHECK (state IN (
      'planning', 'planned', 'running', 'completed', 'needs_attention', 'cancelled'
    )),
    summary TEXT,
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (task_id, ordinal),
    FOREIGN KEY (owner_id, task_id) REFERENCES tasks(owner_id, task_id) ON DELETE RESTRICT
);

CREATE INDEX idx_task_phases_task_order ON task_phases(task_id, ordinal);

CREATE TABLE task_planner_calls (
    call_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    phase_id TEXT NOT NULL REFERENCES task_phases(phase_id) ON DELETE RESTRICT,
    stage TEXT NOT NULL CHECK (stage IN ('phase_plan', 'outcome')),
    request_json TEXT NOT NULL CHECK (json_valid(request_json)),
    planned_tokens INTEGER NOT NULL CHECK (planned_tokens >= 0),
    response_text TEXT,
    state TEXT NOT NULL CHECK (state IN ('planning', 'completed', 'needs_attention')),
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (phase_id, stage),
    FOREIGN KEY (owner_id, task_id) REFERENCES tasks(owner_id, task_id) ON DELETE RESTRICT
);

CREATE TRIGGER task_planner_calls_identity_immutable
BEFORE UPDATE OF call_id, owner_id, task_id, phase_id, stage, request_json, created_at
ON task_planner_calls
BEGIN SELECT RAISE(ABORT, 'Task planner call identity is immutable'); END;

CREATE TRIGGER task_planner_calls_durable BEFORE DELETE ON task_planner_calls
BEGIN SELECT RAISE(ABORT, 'Task planner calls are durable'); END;

CREATE TRIGGER task_phase_process_snapshot_immutable
BEFORE UPDATE OF process_snapshot_json ON task_phases
WHEN OLD.process_snapshot_json IS NOT NULL AND NEW.process_snapshot_json IS NOT OLD.process_snapshot_json
BEGIN SELECT RAISE(ABORT, 'Task phase process snapshot is immutable'); END;

CREATE TRIGGER task_phase_catalog_snapshot_immutable
BEFORE UPDATE OF catalog_snapshot_json ON task_phases
WHEN OLD.catalog_snapshot_json IS NOT NULL AND NEW.catalog_snapshot_json IS NOT OLD.catalog_snapshot_json
BEGIN SELECT RAISE(ABORT, 'Task phase catalog snapshot is immutable'); END;

CREATE TRIGGER task_phase_planning_input_immutable
BEFORE UPDATE OF planning_input_json ON task_phases
WHEN OLD.planning_input_json IS NOT NULL AND NEW.planning_input_json IS NOT OLD.planning_input_json
BEGIN SELECT RAISE(ABORT, 'Task phase planning input is immutable'); END;

CREATE TRIGGER task_phase_graph_immutable
BEFORE UPDATE OF graph_json ON task_phases
WHEN OLD.graph_json IS NOT NULL AND NEW.graph_json IS NOT OLD.graph_json
BEGIN SELECT RAISE(ABORT, 'Task phase graph is immutable'); END;

CREATE TRIGGER task_phase_workflow_identity_immutable
BEFORE UPDATE OF workflow_id ON task_phases
WHEN OLD.workflow_id IS NOT NULL AND NEW.workflow_id IS NOT OLD.workflow_id
BEGIN SELECT RAISE(ABORT, 'Task phase Workflow identity is immutable'); END;
