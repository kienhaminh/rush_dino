-- Adds the Space ledger: which migrations each Space applied and every schema object
-- they created, so the core can upgrade a Space and uninstall exactly what it added.
-- Contract: features/spaces.md, "Lifecycle: install, switch, uninstall".

CREATE TABLE space_migrations (
    space_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    description TEXT NOT NULL,
    checksum BLOB NOT NULL,
    applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (space_id, version)
);

CREATE TABLE space_objects (
    space_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('table', 'index', 'trigger', 'view')),
    name TEXT NOT NULL PRIMARY KEY
);

CREATE INDEX space_objects_by_space ON space_objects (space_id);
