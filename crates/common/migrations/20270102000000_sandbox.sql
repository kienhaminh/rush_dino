-- RushDino 3-Zone Machine-Wide Sandbox persistence: grants, git checkpoints, and pending approvals.

CREATE TABLE IF NOT EXISTS sandbox_grants (
    bot_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    value TEXT NOT NULL,
    granted_by TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, kind, value)
);

CREATE TABLE IF NOT EXISTS sandbox_checkpoints (
    id TEXT NOT NULL PRIMARY KEY,
    run_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    repo TEXT NOT NULL,
    snapshot_ref TEXT NOT NULL,
    head_before TEXT,
    untracked_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    restored_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_sandbox_checkpoints_created_at
    ON sandbox_checkpoints(created_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS idx_sandbox_checkpoints_run_repo
    ON sandbox_checkpoints(run_id, repo);

CREATE TABLE IF NOT EXISTS sandbox_pending (
    id TEXT NOT NULL PRIMARY KEY,
    bot_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    value TEXT NOT NULL,
    reason TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_sandbox_pending_status
    ON sandbox_pending(status, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_sandbox_pending_lookup
    ON sandbox_pending(bot_id, kind, value, status);
