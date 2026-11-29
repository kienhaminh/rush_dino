CREATE TABLE agent_messages (
  id TEXT PRIMARY KEY,
  from_agent TEXT NOT NULL,
  to_agent TEXT NOT NULL,
  content TEXT NOT NULL,
  read INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'pending',
  reply_to_message_id TEXT,
  failure_reason TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_agent_messages_to
  ON agent_messages(to_agent, read, created_at DESC);

CREATE INDEX idx_agent_messages_pending
  ON agent_messages(to_agent, state, created_at DESC);

CREATE TABLE project_pm (
  project_id TEXT PRIMARY KEY NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  agent_id TEXT NOT NULL UNIQUE,
  state TEXT NOT NULL CHECK (state IN ('pending', 'initializing', 'ready', 'failed')),
  error TEXT,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE project_team_members (
  agent_id TEXT PRIMARY KEY NOT NULL,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK (role IN ('pm', 'specialist')),
  manager_agent_id TEXT REFERENCES project_team_members(agent_id) ON DELETE CASCADE,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  CHECK ((role = 'pm' AND manager_agent_id IS NULL) OR (role = 'specialist' AND manager_agent_id IS NOT NULL))
);

CREATE INDEX idx_project_team_members_project
    ON project_team_members(project_id, role, manager_agent_id, agent_id);

CREATE TABLE project_requests (
  message_id TEXT PRIMARY KEY REFERENCES agent_messages(id) ON DELETE CASCADE,
  run_id TEXT NOT NULL UNIQUE REFERENCES runtime_runs(id) ON DELETE CASCADE,
  bootstrap_completed INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE project_result_messages (
  run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  message_id TEXT UNIQUE REFERENCES messages(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL
);
