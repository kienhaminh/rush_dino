CREATE TABLE epoch_retention_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_cleanup_json TEXT NOT NULL
);
