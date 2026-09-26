-- Folders associated with projects for workspace directories.
CREATE TABLE IF NOT EXISTS project_folders (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(project_id, path)
);

CREATE INDEX IF NOT EXISTS idx_project_folders_project ON project_folders(project_id, created_at ASC);
