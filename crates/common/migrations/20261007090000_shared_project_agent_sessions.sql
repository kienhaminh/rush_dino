ALTER TABLE runtime_run_projects ADD COLUMN session_id TEXT;
UPDATE runtime_run_projects SET session_id = agent_id WHERE session_id IS NULL;

ALTER TABLE project_pm RENAME TO project_pm_legacy;
CREATE TABLE project_pm (
  project_id TEXT PRIMARY KEY NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  agent_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'initializing', 'ready', 'failed')),
  error TEXT,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO project_pm (project_id, agent_id, session_id, state, error, created_at, updated_at)
SELECT project_id, agent_id, agent_id, state, error, created_at, updated_at
FROM project_pm_legacy;
DROP TABLE project_pm_legacy;

DROP INDEX IF EXISTS idx_project_team_members_project;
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
  CHECK ((role = 'pm' AND manager_agent_id IS NULL) OR (role = 'specialist' AND manager_agent_id IS NOT NULL))
);
INSERT INTO project_team_members (project_id, agent_id, session_id, role, manager_agent_id, created_at)
SELECT project_id, agent_id, agent_id, role, manager_agent_id, created_at
FROM project_team_members_legacy;
DROP TABLE project_team_members_legacy;
CREATE INDEX idx_project_team_members_project
    ON project_team_members(project_id, role, manager_agent_id, agent_id);

ALTER TABLE agent_messages ADD COLUMN queue_key TEXT NOT NULL DEFAULT '';
UPDATE agent_messages SET queue_key = to_agent;
UPDATE agent_messages
SET queue_key = (
  SELECT p.session_id
  FROM project_requests q
  JOIN runtime_run_projects p ON p.run_id = q.run_id
  WHERE q.message_id = agent_messages.id
)
WHERE EXISTS (SELECT 1 FROM project_requests q WHERE q.message_id = agent_messages.id);
DROP INDEX IF EXISTS idx_agent_messages_pending;
CREATE INDEX idx_agent_messages_pending
  ON agent_messages(queue_key, state, created_at DESC);
