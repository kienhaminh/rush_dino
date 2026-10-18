CREATE TABLE studios (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    active_revision INTEGER,
    approved_permissions_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE studio_revisions (
    studio_id TEXT NOT NULL REFERENCES studios(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision > 0),
    status TEXT NOT NULL CHECK (status IN ('ready', 'awaiting_approval', 'rejected')),
    manifest_json TEXT NOT NULL,
    permissions_json TEXT NOT NULL,
    bundle_hash TEXT NOT NULL,
    file_count INTEGER NOT NULL,
    byte_size INTEGER NOT NULL,
    author TEXT NOT NULL,
    decided_by TEXT,
    decided_at TEXT,
    created_at TEXT NOT NULL,
    PRIMARY KEY (studio_id, revision)
);
