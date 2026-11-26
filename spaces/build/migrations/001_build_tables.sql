CREATE TABLE build_repos (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    default_branch TEXT NOT NULL DEFAULT 'main',
    description TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE build_sessions (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    repo_id TEXT REFERENCES build_repos(id) ON DELETE SET NULL,
    repo_path TEXT NOT NULL DEFAULT '',
    base_branch TEXT NOT NULL DEFAULT 'main',
    branch_name TEXT,
    conversation_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    mode TEXT NOT NULL DEFAULT 'auto_run' CHECK (mode IN ('auto_run', 'confirm_plan')),
    status TEXT NOT NULL DEFAULT 'intake' CHECK (status IN ('intake', 'analyzing', 'planning', 'building', 'reviewing', 'waiting_user', 'done', 'blocked')),
    summary TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX build_sessions_repo_status_idx
    ON build_sessions(repo_id, status, updated_at);

CREATE TABLE build_runs (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES build_sessions(id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running',
    summary TEXT NOT NULL DEFAULT '',
    verification_output TEXT NOT NULL DEFAULT '',
    started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    finished_at TEXT
);

CREATE INDEX build_runs_session_idx
    ON build_runs(session_id, started_at);
