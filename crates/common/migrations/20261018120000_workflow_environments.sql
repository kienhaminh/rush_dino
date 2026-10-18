-- Runnable environments: a branch worktree of a Project folder with long-lived services run by
-- the environment's Supervisor. Task, phase, Workflow and node columns name the owner when a
-- Workflow node created it, one environment per node; `candidate_commit` is the worktree HEAD the
-- services started from.
CREATE TABLE workflow_environments (
    id TEXT PRIMARY KEY,
    task_id TEXT,
    phase_id TEXT,
    workflow_id TEXT,
    node_id TEXT,
    project_id TEXT NOT NULL,
    project_slug TEXT NOT NULL,
    source_folder_id TEXT,
    repository TEXT NOT NULL,
    worktree_path TEXT NOT NULL UNIQUE,
    branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    candidate_commit TEXT,
    spec_hash TEXT NOT NULL,
    proxy_mode TEXT NOT NULL CHECK (proxy_mode IN ('shared', 'dedicated')),
    state TEXT NOT NULL CHECK (state IN ('provisioning', 'ready', 'stopped', 'failed')),
    error TEXT,
    data_strategy TEXT NOT NULL DEFAULT 'none',
    data_ref TEXT,
    created_at TEXT NOT NULL,
    last_active_at TEXT NOT NULL,
    expires_at TEXT,
    UNIQUE (workflow_id, node_id)
);

CREATE INDEX idx_workflow_environments_project ON workflow_environments(project_id, created_at);
CREATE INDEX idx_workflow_environments_task ON workflow_environments(task_id) WHERE task_id IS NOT NULL;
CREATE INDEX idx_workflow_environments_workflow ON workflow_environments(workflow_id) WHERE workflow_id IS NOT NULL;
CREATE INDEX idx_workflow_environments_expiry ON workflow_environments(expires_at) WHERE expires_at IS NOT NULL;

-- One row per declared service. `domain_label` is the Supervisor domain of the current or last
-- launch, `execution_id` its Supervisor execution; both stay after a stop so a restarted server
-- can reap what a crash left running.
CREATE TABLE workflow_environment_services (
    environment_id TEXT NOT NULL REFERENCES workflow_environments(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    position INTEGER NOT NULL,
    is_primary INTEGER NOT NULL CHECK (is_primary IN (0, 1)),
    port INTEGER,
    domain_label TEXT,
    execution_id TEXT,
    state TEXT NOT NULL CHECK (state IN ('stopped', 'starting', 'running', 'failed')),
    PRIMARY KEY (environment_id, name)
);
