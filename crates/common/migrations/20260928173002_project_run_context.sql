CREATE TABLE runtime_run_projects (
    run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL,
    origin_conversation_id TEXT NOT NULL REFERENCES conversations(id),
    root_run_id TEXT REFERENCES runtime_runs(id) ON DELETE SET NULL
);
CREATE INDEX idx_runtime_run_projects_project ON runtime_run_projects(project_id, run_id);

CREATE TABLE work_project_context (
    work_id TEXT PRIMARY KEY REFERENCES works(work_id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    agent_id TEXT
);
INSERT INTO work_project_context (work_id, project_id)
SELECT p.work_id, p.project_id FROM project_workflows p JOIN works w ON w.work_id=p.work_id
WHERE project_id = (SELECT project_id FROM project_workflows p2 WHERE p2.work_id = p.work_id ORDER BY created_at, project_id LIMIT 1);
