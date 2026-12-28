-- Local authority to reserve one output during synthesis. Never transfer the grant.
CREATE TABLE task_auto_delivery (
    task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    grant_hash TEXT NOT NULL,
    PRIMARY KEY(task_id, revision)
);
