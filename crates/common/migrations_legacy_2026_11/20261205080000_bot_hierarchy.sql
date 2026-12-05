-- Bot hierarchy and per-bot task boards: whom each bot reports to (NULL means Main), whether
-- a bot pulls its next board task by itself, subtasks, work areas, and notes managers leave on
-- a task without touching the bot's running turn. Existing rows keep working unchanged.
ALTER TABLE bots ADD COLUMN reports_to TEXT;
ALTER TABLE bots ADD COLUMN autopull_paused INTEGER NOT NULL DEFAULT 0;
ALTER TABLE bots ADD COLUMN autopull_streak INTEGER NOT NULL DEFAULT 0;

ALTER TABLE bot_tasks ADD COLUMN parent_id TEXT REFERENCES bot_tasks(id) ON DELETE SET NULL;
ALTER TABLE bot_tasks ADD COLUMN areas_json TEXT NOT NULL DEFAULT '[]';

CREATE TABLE bot_task_notes (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    seen_at TEXT
);

CREATE INDEX idx_bot_task_notes_task ON bot_task_notes(task_id, created_at);
