-- Dynamic graph revisions and attempts extend the existing Work authority.
CREATE TABLE orchestration_graph_revisions (
    revision_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    graph_json TEXT NOT NULL,
    graph_digest TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (work_id, ordinal),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id)
);
CREATE TRIGGER orchestration_graph_revisions_immutable BEFORE UPDATE ON orchestration_graph_revisions
BEGIN SELECT RAISE(ABORT, 'graph revisions are immutable'); END;
CREATE TRIGGER orchestration_graph_revisions_durable BEFORE DELETE ON orchestration_graph_revisions
BEGIN SELECT RAISE(ABORT, 'graph revisions are durable'); END;

CREATE TABLE orchestration_graph_attempts (
    attempt_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    work_id TEXT NOT NULL,
    revision_id TEXT NOT NULL,
    node_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    status TEXT NOT NULL CHECK (status IN ('running','succeeded','failed','unknown')),
    input_json TEXT NOT NULL,
    output TEXT,
    error TEXT,
    output_digest TEXT,
    started_at TEXT NOT NULL,
    completed_at TEXT,
    UNIQUE (revision_id, node_id, ordinal),
    FOREIGN KEY (owner_id, work_id) REFERENCES orchestration_works(owner_id, work_id),
    FOREIGN KEY (revision_id) REFERENCES orchestration_graph_revisions(revision_id),
    FOREIGN KEY (work_id, attempt_id) REFERENCES orchestration_budget_ledger(work_id, reservation_id)
);
CREATE UNIQUE INDEX orchestration_graph_active_node
    ON orchestration_graph_attempts(revision_id,node_id) WHERE status IN ('running','unknown');
CREATE TRIGGER orchestration_graph_attempt_identity_immutable
BEFORE UPDATE OF attempt_id,owner_id,work_id,revision_id,node_id,ordinal,input_json,started_at ON orchestration_graph_attempts
BEGIN SELECT RAISE(ABORT, 'graph attempt identity is immutable'); END;
CREATE TRIGGER orchestration_graph_attempt_terminal_immutable BEFORE UPDATE ON orchestration_graph_attempts
WHEN OLD.status IN ('succeeded','failed')
BEGIN SELECT RAISE(ABORT, 'graph result is immutable'); END;
CREATE TRIGGER orchestration_graph_attempts_durable BEFORE DELETE ON orchestration_graph_attempts
BEGIN SELECT RAISE(ABORT, 'graph attempts are durable'); END;

CREATE TABLE orchestration_graph_deliveries (
    work_id TEXT NOT NULL,
    event_cursor INTEGER NOT NULL,
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL UNIQUE,
    channel_id TEXT,
    recipient TEXT,
    thread_id TEXT,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','sending','delivered','unknown')),
    error TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TEXT,
    created_at TEXT NOT NULL,
    PRIMARY KEY (work_id,event_cursor),
    FOREIGN KEY (work_id,event_cursor) REFERENCES orchestration_events(work_id,cursor)
);
