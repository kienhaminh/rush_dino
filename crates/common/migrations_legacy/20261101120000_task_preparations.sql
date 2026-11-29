-- Adds the Preparation stage of a Task started from an idea (ADR 0065): Rex reads the
-- named context, asks at most three questions and proposes the request, Done when
-- criteria and Phase 1 Workflow. No phase exists until the operator approves the proposal.
CREATE TABLE task_preparations (
    task_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    idea TEXT NOT NULL,
    context_json TEXT NOT NULL CHECK (json_valid(context_json)),
    state TEXT NOT NULL CHECK (state IN (
      'reading', 'asking', 'proposing', 'proposed', 'approved', 'cancelled'
    )),
    questions_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(questions_json)),
    proposal_json TEXT CHECK (proposal_json IS NULL OR json_valid(proposal_json)),
    approved_json TEXT CHECK (approved_json IS NULL OR json_valid(approved_json)),
    asked_at TEXT,
    proposed_at TEXT,
    approved_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (owner_id, task_id) REFERENCES tasks(owner_id, task_id) ON DELETE RESTRICT
);

CREATE INDEX idx_task_preparations_open ON task_preparations(owner_id, task_id)
  WHERE state IN ('reading', 'proposing');

CREATE TRIGGER task_preparations_idea_immutable
BEFORE UPDATE OF task_id, owner_id, idea, context_json, created_at ON task_preparations
BEGIN SELECT RAISE(ABORT, 'Task preparation idea is immutable'); END;

CREATE TRIGGER task_preparations_approval_immutable
BEFORE UPDATE OF approved_json, proposal_json ON task_preparations
WHEN OLD.approved_json IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'An approved Task proposal is immutable'); END;

CREATE TRIGGER task_preparations_durable BEFORE DELETE ON task_preparations
BEGIN SELECT RAISE(ABORT, 'Task preparations are durable'); END;

CREATE TABLE task_preparation_calls (
    call_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES task_preparations(task_id) ON DELETE RESTRICT,
    stage TEXT NOT NULL CHECK (stage IN ('clarify', 'propose')),
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    request_json TEXT NOT NULL CHECK (json_valid(request_json)),
    response_text TEXT,
    state TEXT NOT NULL CHECK (state IN ('planning', 'completed', 'needs_attention')),
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (task_id, stage, attempt)
);

CREATE TRIGGER task_preparation_calls_identity_immutable
BEFORE UPDATE OF call_id, owner_id, task_id, stage, attempt, request_json, created_at
ON task_preparation_calls
BEGIN SELECT RAISE(ABORT, 'Task preparation call identity is immutable'); END;

CREATE TRIGGER task_preparation_calls_durable BEFORE DELETE ON task_preparation_calls
BEGIN SELECT RAISE(ABORT, 'Task preparation calls are durable'); END;
