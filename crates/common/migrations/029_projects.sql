-- Projects and workflow association tables for project workspaces.
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    path TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS project_workflows (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    work_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (project_id, work_id)
);

CREATE INDEX IF NOT EXISTS idx_project_workflows_project ON project_workflows(project_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_project_workflows_work ON project_workflows(work_id);
