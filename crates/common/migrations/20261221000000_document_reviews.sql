-- Bind each review decision to one task, reviewer and immutable Space document revision.
CREATE TABLE document_reviews (
    id TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    requested_by TEXT NOT NULL,
    reviewer TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','changes_requested')),
    comment TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT,
    FOREIGN KEY(space_id,path,revision) REFERENCES knowledge_revisions(space_id,path,revision)
);
CREATE INDEX document_reviews_path ON document_reviews(space_id,path,created_at);
