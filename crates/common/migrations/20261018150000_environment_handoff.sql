-- Environment handoff: an environment merged into its base ends `handed_off`, a discarded one
-- `discarded`; both keep their row, without worktree or database, until the collector removes it
-- at `expires_at`. `base_ref` is the branch a merge or pull request targets, `pr_url` the pull
-- request opened from the branch. SQLite cannot widen a CHECK, so both tables are rebuilt; the
-- services table points at the new environments table so every foreign key holds at commit.

CREATE TABLE workflow_environments_new (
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
    base_ref TEXT,
    candidate_commit TEXT,
    spec_hash TEXT NOT NULL,
    proxy_mode TEXT NOT NULL CHECK (proxy_mode IN ('shared', 'dedicated')),
    state TEXT NOT NULL CHECK (state IN (
        'provisioning', 'ready', 'stopped', 'failed', 'handed_off', 'discarded'
    )),
    error TEXT,
    data_strategy TEXT NOT NULL DEFAULT 'none',
    data_ref TEXT,
    pr_url TEXT,
    created_at TEXT NOT NULL,
    last_active_at TEXT NOT NULL,
    expires_at TEXT,
    UNIQUE (workflow_id, node_id)
);

CREATE TABLE workflow_environment_services_new (
    environment_id TEXT NOT NULL REFERENCES workflow_environments_new(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    position INTEGER NOT NULL,
    is_primary INTEGER NOT NULL CHECK (is_primary IN (0, 1)),
    port INTEGER,
    domain_label TEXT,
    execution_id TEXT,
    state TEXT NOT NULL CHECK (state IN ('stopped', 'starting', 'running', 'failed')),
    PRIMARY KEY (environment_id, name)
);

INSERT INTO workflow_environments_new (
    id, task_id, phase_id, workflow_id, node_id, project_id, project_slug, source_folder_id,
    repository, worktree_path, branch, base_commit, candidate_commit, spec_hash, proxy_mode,
    state, error, data_strategy, data_ref, created_at, last_active_at, expires_at
)
SELECT id, task_id, phase_id, workflow_id, node_id, project_id, project_slug, source_folder_id,
    repository, worktree_path, branch, base_commit, candidate_commit, spec_hash, proxy_mode,
    state, error, data_strategy, data_ref, created_at, last_active_at, expires_at
FROM workflow_environments;

INSERT INTO workflow_environment_services_new (
    environment_id, name, position, is_primary, port, domain_label, execution_id, state
)
SELECT environment_id, name, position, is_primary, port, domain_label, execution_id, state
FROM workflow_environment_services;

DROP TABLE workflow_environment_services;
DROP TABLE workflow_environments;
ALTER TABLE workflow_environments_new RENAME TO workflow_environments;
ALTER TABLE workflow_environment_services_new RENAME TO workflow_environment_services;

CREATE INDEX idx_workflow_environments_project ON workflow_environments(project_id, created_at);
CREATE INDEX idx_workflow_environments_task ON workflow_environments(task_id) WHERE task_id IS NOT NULL;
CREATE INDEX idx_workflow_environments_workflow ON workflow_environments(workflow_id) WHERE workflow_id IS NOT NULL;
CREATE INDEX idx_workflow_environments_expiry ON workflow_environments(expires_at) WHERE expires_at IS NOT NULL;
