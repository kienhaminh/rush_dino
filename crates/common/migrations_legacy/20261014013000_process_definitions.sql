-- Reusable one-phase guidance; executions retain their own immutable snapshot.
CREATE TABLE process_definitions (
    owner_id TEXT NOT NULL,
    id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, id)
);

CREATE TABLE process_revisions (
    owner_id TEXT NOT NULL,
    process_id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    definition_json TEXT NOT NULL CHECK (json_valid(definition_json)),
    created_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, process_id, version),
    FOREIGN KEY (owner_id, process_id) REFERENCES process_definitions(owner_id, id)
);

CREATE TRIGGER process_revisions_immutable BEFORE UPDATE ON process_revisions
BEGIN SELECT RAISE(ABORT, 'Workflow process revisions are immutable'); END;

CREATE TRIGGER process_revisions_durable BEFORE DELETE ON process_revisions
BEGIN SELECT RAISE(ABORT, 'Workflow process revisions are durable'); END;
