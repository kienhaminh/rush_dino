-- Adds the durable Kanban `bot_tasks` board for tracking and dispatching bot work (docs/features/web-app.md).
CREATE TABLE IF NOT EXISTS bot_tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'backlog' CHECK (status IN ('backlog', 'in_progress', 'review', 'blocked', 'done')),
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'urgent')),
    assigned_agent TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    last_message_id TEXT,
    expected_proof TEXT,
    labels_json TEXT NOT NULL DEFAULT '[]',
    created_by TEXT NOT NULL DEFAULT 'operator',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_bot_tasks_status_pos
    ON bot_tasks(status, position ASC, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_bot_tasks_agent
    ON bot_tasks(assigned_agent, status);
CREATE INDEX IF NOT EXISTS idx_bot_tasks_message
    ON bot_tasks(last_message_id);
