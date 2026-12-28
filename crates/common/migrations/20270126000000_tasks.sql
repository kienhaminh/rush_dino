-- The task row is also the durable ready queue. No chat history is imported.
CREATE TABLE tasks (
    task_id TEXT PRIMARY KEY NOT NULL,
    source_key TEXT NOT NULL,
    objective_key TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (json_valid(origin)),
    created_by TEXT NOT NULL,
    assignee_bot_id TEXT NOT NULL,
    execution_conversation_id TEXT NOT NULL UNIQUE,
    goal TEXT NOT NULL,
    space_id TEXT,
    due_at INTEGER,
    parent_task_id TEXT REFERENCES tasks(task_id),
    parent_revision INTEGER,
    depth INTEGER NOT NULL DEFAULT 0 CHECK (depth BETWEEN 0 AND 8),
    revision INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('todo','in_progress','waiting','done','cancelled')),
    run_id TEXT,
    lease_token TEXT,
    lease_expires_at INTEGER,
    wake_at INTEGER,
    waiting_reason TEXT,
    waiting_children INTEGER NOT NULL DEFAULT 0,
    question_id TEXT UNIQUE,
    answer TEXT,
    result TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    CHECK ((parent_task_id IS NULL) = (parent_revision IS NULL)),
    CHECK ((status = 'in_progress') = (lease_token IS NOT NULL)),
    CHECK ((status = 'in_progress') = (lease_expires_at IS NOT NULL)),
    CHECK ((status = 'in_progress') = (run_id IS NOT NULL)),
    CHECK ((status = 'done') = (result IS NOT NULL)),
    UNIQUE(source_key, objective_key)
);
CREATE INDEX tasks_by_parent ON tasks(parent_task_id, parent_revision);
CREATE INDEX tasks_ready ON tasks(status, created_at);
CREATE INDEX tasks_wake ON tasks(wake_at) WHERE wake_at IS NOT NULL;
CREATE INDEX tasks_expiry ON tasks(lease_expires_at) WHERE lease_expires_at IS NOT NULL;

CREATE TABLE task_answers (
    source_key TEXT PRIMARY KEY NOT NULL,
    question_id TEXT NOT NULL UNIQUE,
    task_id TEXT NOT NULL REFERENCES tasks(task_id),
    answer TEXT NOT NULL
);

CREATE TABLE task_deliveries (
    delivery_id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES tasks(task_id),
    revision INTEGER NOT NULL,
    question_id TEXT,
    text TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','sending','sent','blocked','unknown'))
);
CREATE UNIQUE INDEX task_delivery_once ON task_deliveries(task_id, revision, coalesce(question_id,''));
CREATE INDEX task_delivery_ready ON task_deliveries(status);

CREATE VIEW task_state AS
SELECT t.*, (SELECT d.status FROM task_deliveries d WHERE d.task_id=t.task_id
             AND d.revision=t.revision AND d.question_id IS t.question_id) AS delivery_status
FROM tasks t;
