ALTER TABLE build_repos ADD COLUMN instructions TEXT NOT NULL DEFAULT '';
ALTER TABLE build_repos ADD COLUMN default_dispatch_mode TEXT NOT NULL DEFAULT 'main_coordinator';
ALTER TABLE build_repos ADD COLUMN default_execution_mode TEXT NOT NULL DEFAULT 'auto_run';
ALTER TABLE build_sessions ADD COLUMN dispatch_mode TEXT NOT NULL DEFAULT 'main_coordinator';

CREATE TABLE build_project_assignments (
    id TEXT PRIMARY KEY NOT NULL,
    repo_id TEXT NOT NULL REFERENCES build_repos(id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL,
    role_label TEXT NOT NULL DEFAULT '',
    responsibilities TEXT NOT NULL DEFAULT '',
    file_scope TEXT NOT NULL DEFAULT '',
    auto_read INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE(repo_id, agent_id)
);

CREATE INDEX build_project_assignments_repo_idx
    ON build_project_assignments(repo_id, priority, agent_id);
