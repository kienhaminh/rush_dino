-- A page revision is scoped to its Space and path, even for identical bytes.
CREATE TABLE knowledge_revisions (
    space_id TEXT NOT NULL,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    content TEXT NOT NULL,
    PRIMARY KEY (space_id, path, revision)
);
CREATE TABLE knowledge_shares (
    space_id TEXT NOT NULL,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    PRIMARY KEY (space_id, path)
);
