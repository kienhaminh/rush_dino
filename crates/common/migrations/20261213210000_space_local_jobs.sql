-- Pending device work is server-local runtime state, never transferred with a Space.
CREATE TABLE space_local_jobs (
    id TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    operation_id TEXT NOT NULL,
    local_id TEXT NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL,
    modified_at TEXT NOT NULL,
    grant_hash TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'waiting_for_device',
    lease_id TEXT,
    lease_until TEXT,
    result TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    expires_at TEXT NOT NULL DEFAULT (datetime('now', '+1 day')),
    UNIQUE(space_id, operation_id)
);
