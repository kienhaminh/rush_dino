CREATE TABLE project_team_members (
    agent_id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('pm', 'specialist')),
    manager_agent_id TEXT REFERENCES project_team_members(agent_id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CHECK (
        (role = 'pm' AND manager_agent_id IS NULL) OR
        (role = 'specialist' AND manager_agent_id IS NOT NULL)
    )
);

CREATE INDEX idx_project_team_members_project
    ON project_team_members(project_id, role, manager_agent_id, agent_id);
