-- The old Space packages' tables, as their migrations on dev (289b266a) left them: the
-- legacy import's test fixture.

-- spaces/build/migrations/001_build_tables.sql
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

-- spaces/build/migrations/002_build_projects.sql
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

-- spaces/build/migrations/003_simplify_projects.sql
DROP TABLE build_project_assignments;

ALTER TABLE build_repos DROP COLUMN instructions;
ALTER TABLE build_repos DROP COLUMN default_dispatch_mode;
ALTER TABLE build_repos DROP COLUMN default_execution_mode;
ALTER TABLE build_repos DROP COLUMN description;
ALTER TABLE build_repos ADD COLUMN source_url TEXT;

ALTER TABLE build_sessions DROP COLUMN dispatch_mode;
ALTER TABLE build_sessions DROP COLUMN mode;

-- spaces/build/migrations/004_session_worktrees.sql
-- A session's own git worktree inside its project, when it has one (docs/features/spaces.md).
ALTER TABLE build_sessions ADD COLUMN worktree_path TEXT;

-- spaces/build/migrations/005_pins.sql
-- When the operator pinned a project or session to the Build sidebar's Pinned list (docs/features/web-app.md).
ALTER TABLE build_repos ADD COLUMN pinned_at TEXT;
ALTER TABLE build_sessions ADD COLUMN pinned_at TEXT;

-- spaces/build/migrations/006_threads.sql
-- Threads: the named strands Dino splits a Build Session's work into (docs/features/spaces.md#threads-and-progress).
-- A thread stores only its name, description and order; its progress is always read from the
-- session's board tasks labelled `build-thread:<id>`, never stored. Threads go with their session.
CREATE TABLE build_threads (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES build_sessions(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX build_threads_session_idx
    ON build_threads(session_id, position);

-- spaces/design/migrations/001_design_files.sql
CREATE TABLE design_files (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    conversation_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- spaces/office/migrations/001_office_pages.sql
CREATE TABLE office_pages (
    id TEXT PRIMARY KEY NOT NULL,
    parent_id TEXT REFERENCES office_pages(id) ON DELETE CASCADE,
    section TEXT NOT NULL DEFAULT 'team' CHECK (section IN ('team', 'private')),
    title TEXT NOT NULL DEFAULT '',
    properties TEXT NOT NULL DEFAULT '{}',
    blocks TEXT NOT NULL DEFAULT '[]',
    conversation_id TEXT,
    trashed_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX office_pages_parent_idx ON office_pages(parent_id, created_at);

-- spaces/office/migrations/002_office_page_authors.sql
-- Who wrote a page: a bot id, or NULL for the operator.
ALTER TABLE office_pages ADD COLUMN created_by TEXT;

-- spaces/research/migrations/001_research_tables.sql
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
