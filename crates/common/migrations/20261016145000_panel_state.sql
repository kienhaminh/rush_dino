CREATE TABLE panel_states (
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    panel_id TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    source_hash TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    values_json TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (message_id, panel_id, owner_id)
);
