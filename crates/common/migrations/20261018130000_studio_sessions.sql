CREATE TABLE studio_sessions (
    conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    studio_id TEXT NOT NULL REFERENCES studios(id) ON DELETE CASCADE,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    state_json TEXT,
    state_revision INTEGER,
    state_updated_at TEXT,
    created_at TEXT NOT NULL
);

CREATE UNIQUE INDEX idx_studio_sessions_project
    ON studio_sessions(studio_id, project_id) WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX idx_studio_sessions_unbound
    ON studio_sessions(studio_id) WHERE project_id IS NULL;
