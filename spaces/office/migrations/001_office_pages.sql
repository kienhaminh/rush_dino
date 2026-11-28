CREATE TABLE office_pages (
    id TEXT PRIMARY KEY NOT NULL,
    parent_id TEXT REFERENCES office_pages(id) ON DELETE CASCADE,
    section TEXT NOT NULL DEFAULT 'team' CHECK (section IN ('team', 'private')),
    title TEXT NOT NULL DEFAULT '',
    properties TEXT NOT NULL DEFAULT '{}',
    blocks TEXT NOT NULL DEFAULT '[]',
    conversation_id TEXT,
    trashed_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX office_pages_parent_idx ON office_pages(parent_id, created_at);
