-- Adds per-bot customizable GrokBot-style avatars, routine local/UTC timezone and
-- quiet-day settings, link from agent_messages to agent_loops, and durable routine run logs.
-- Enforces contracts documented in docs/features/team.md and docs/features/web-app.md.
ALTER TABLE bots ADD COLUMN avatar_json TEXT;
ALTER TABLE agent_loops ADD COLUMN timezone TEXT;
ALTER TABLE agent_loops ADD COLUMN quiet_if_empty INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_messages ADD COLUMN loop_id TEXT;

CREATE TABLE IF NOT EXISTS agent_loop_runs (
    id TEXT PRIMARY KEY,
    loop_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    message_id TEXT,
    status TEXT NOT NULL,
    summary TEXT,
    error TEXT,
    started_at TEXT NOT NULL,
    finished_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_agent_loop_runs_loop_started
    ON agent_loop_runs(loop_id, started_at DESC);
