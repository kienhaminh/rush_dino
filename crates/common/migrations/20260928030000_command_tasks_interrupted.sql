-- When an execution of the task was interrupted with an unknown outcome. The
-- task admits no further effects: it is unknown while any process it launched
-- may still act, then awaits the agent.
ALTER TABLE command_tasks ADD COLUMN interrupted_at TEXT;
