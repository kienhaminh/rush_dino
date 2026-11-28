CREATE TABLE research_projects (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    default_branch TEXT NOT NULL DEFAULT 'main',
    primary_metric TEXT NOT NULL DEFAULT 'success',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE research_experiments (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES research_projects(id) ON DELETE CASCADE,
    parent_id TEXT REFERENCES research_experiments(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    hypothesis TEXT NOT NULL DEFAULT '',
    command TEXT NOT NULL DEFAULT '',
    base_branch TEXT NOT NULL DEFAULT 'main',
    branch_name TEXT,
    conversation_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'planned' CHECK (status IN ('planned', 'running', 'done', 'failed', 'frozen')),
    summary TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX research_experiments_project_idx
    ON research_experiments(project_id, created_at);

CREATE TABLE research_runs (
    id TEXT PRIMARY KEY NOT NULL,
    experiment_id TEXT NOT NULL REFERENCES research_experiments(id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    backend TEXT NOT NULL DEFAULT 'local',
    status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('queued', 'running', 'done', 'failed', 'oom', 'cancelled')),
    sessions_done INTEGER NOT NULL DEFAULT 0,
    sessions_total INTEGER,
    metrics TEXT NOT NULL DEFAULT '{}',
    series TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    finished_at TEXT
);

CREATE INDEX research_runs_experiment_idx
    ON research_runs(experiment_id, created_at);

CREATE TABLE research_papers (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES research_projects(id) ON DELETE CASCADE,
    experiment_id TEXT REFERENCES research_experiments(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT '',
    url TEXT,
    quote TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX research_papers_project_idx
    ON research_papers(project_id, created_at);
