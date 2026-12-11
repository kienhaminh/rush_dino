ALTER TABLE project_team_members RENAME TO project_team_members_legacy;

CREATE TABLE project_team_members (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  agent_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('pm', 'specialist')),
  manager_agent_id TEXT,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (project_id, agent_id),
  UNIQUE (project_id, session_id),
  FOREIGN KEY (project_id, manager_agent_id)
    REFERENCES project_team_members(project_id, agent_id) ON DELETE CASCADE,
  CHECK ((role = 'pm' AND manager_agent_id IS NULL) OR role = 'specialist')
);

INSERT INTO project_team_members
  (project_id, agent_id, session_id, role, manager_agent_id, created_at)
SELECT project_id, agent_id, session_id, role, manager_agent_id, created_at
FROM project_team_members_legacy;

DROP TABLE project_team_members_legacy;

CREATE INDEX idx_project_team_members_project
  ON project_team_members(project_id, role, manager_agent_id, agent_id);

ALTER TABLE project_requests
  ADD COLUMN model_selection TEXT NOT NULL DEFAULT 'auto'
  CHECK (model_selection IN ('manual', 'auto'));

ALTER TABLE project_requests ADD COLUMN origin_session_id TEXT;

ALTER TABLE project_requests
  ADD COLUMN thinking_level TEXT
  CHECK (thinking_level IS NULL OR thinking_level IN ('off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'adaptive'));

UPDATE project_team_members AS member
SET manager_agent_id = NULL
WHERE member.role = 'specialist'
  AND member.manager_agent_id IN (
    SELECT pm_member.agent_id FROM project_team_members AS pm_member
    WHERE pm_member.project_id = member.project_id AND pm_member.role = 'pm'
  )
  AND NOT EXISTS (
    SELECT 1
    FROM runtime_run_projects rp
    JOIN runtime_runs r ON r.id = rp.run_id
    WHERE rp.project_id = member.project_id
      AND rp.agent_id = member.manager_agent_id
      AND r.source = 'project_pm'
      AND r.state NOT IN ('completed', 'failed', 'aborted')
  );

DELETE FROM project_team_members AS member
WHERE member.role = 'pm'
  AND NOT EXISTS (
    SELECT 1
    FROM runtime_run_projects rp
    JOIN runtime_runs r ON r.id = rp.run_id
    WHERE rp.project_id = member.project_id
      AND rp.agent_id = member.agent_id
      AND r.source = 'project_pm'
      AND r.state NOT IN ('completed', 'failed', 'aborted')
  );

DELETE FROM project_pm AS pm
WHERE NOT EXISTS (
  SELECT 1
  FROM runtime_run_projects rp
  JOIN runtime_runs r ON r.id = rp.run_id
  WHERE rp.project_id = pm.project_id
    AND rp.agent_id = pm.agent_id
    AND r.source = 'project_pm'
    AND r.state NOT IN ('completed', 'failed', 'aborted')
  );
