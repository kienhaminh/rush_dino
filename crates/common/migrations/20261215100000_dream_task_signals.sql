-- Persist one row per completed bot work interval and a deduplicated set of measured signals.
CREATE TABLE dream_tasks (
    task_id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT NOT NULL,
    status TEXT NOT NULL,
    duration_ms INTEGER,
    total_tokens INTEGER,
    cost_micro_usd INTEGER,
    model TEXT NOT NULL DEFAULT '',
    cohort TEXT NOT NULL DEFAULT '',
    trace_ids TEXT NOT NULL,
    feedback TEXT NOT NULL DEFAULT 'unknown',
    observation_ids TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE dream_task_signals (
    task_id TEXT NOT NULL REFERENCES dream_tasks(task_id) ON DELETE CASCADE,
    detector TEXT NOT NULL,
    signature TEXT NOT NULL,
    occurrences INTEGER NOT NULL,
    PRIMARY KEY(task_id, detector, signature)
);
