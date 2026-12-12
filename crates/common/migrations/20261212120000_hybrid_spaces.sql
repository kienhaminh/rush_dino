-- Metadata travels with the Space; the device grant belongs to this server only.
CREATE TABLE space_local_catalogs (
    space_id TEXT PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
    device_name TEXT NOT NULL,
    last_seen TEXT NOT NULL
);
CREATE TABLE space_local_entries (
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    local_id TEXT NOT NULL,
    path TEXT NOT NULL,
    kind TEXT NOT NULL,
    size INTEGER,
    modified_at TEXT,
    active INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (space_id, local_id),
    UNIQUE (space_id, path)
);
CREATE TABLE space_local_grants (
    space_id TEXT PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL
);
