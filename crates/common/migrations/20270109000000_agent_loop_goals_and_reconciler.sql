-- Normalized long-horizon goal metadata on agent_loops (1 scheduler, 1 turn pipeline),
-- deterministic self-healing reconciler settings, and durable bounded stall-nudge state.

CREATE TABLE agent_loop_goals (
    loop_id TEXT PRIMARY KEY REFERENCES agent_loops(id) ON DELETE CASCADE,
    desired_outcome TEXT NOT NULL,
    completion_criteria TEXT,
    current_state TEXT,
    next_step TEXT,
    goal_status TEXT NOT NULL DEFAULT 'active'
        CHECK (goal_status IN ('active', 'completed', 'blocked', 'abandoned', 'expired')),
    blocker TEXT,
    checks_done INTEGER NOT NULL DEFAULT 0 CHECK (checks_done >= 0),
    max_checks INTEGER NOT NULL DEFAULT 168 CHECK (max_checks >= 1 AND max_checks <= 168),
    expires_at TEXT,
    completed_at TEXT,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_agent_loop_goals_status ON agent_loop_goals(goal_status, expires_at);

-- Deterministic self-healing reconciler settings on the existing singleton row.
ALTER TABLE heartbeat_settings
    ADD COLUMN self_heal_enabled INTEGER NOT NULL DEFAULT 1
        CHECK (self_heal_enabled IN (0, 1));
ALTER TABLE heartbeat_settings
    ADD COLUMN reconcile_interval_secs INTEGER NOT NULL DEFAULT 300
        CHECK (reconcile_interval_secs >= 60 AND reconcile_interval_secs <= 86400);

-- Durable, bounded nudge state for stalled Board tasks (immune to bot_tasks.updated_at churn).
CREATE TABLE task_stall_nudges (
    task_id TEXT PRIMARY KEY REFERENCES bot_tasks(id) ON DELETE CASCADE,
    nudge_count INTEGER NOT NULL DEFAULT 0 CHECK (nudge_count >= 0),
    last_nudged_at TEXT,
    next_nudge_at TEXT,
    updated_at TEXT NOT NULL
);

CREATE TRIGGER task_stall_nudge_reset AFTER UPDATE OF status ON bot_tasks
WHEN OLD.status <> NEW.status AND NEW.status <> 'in_progress' BEGIN
    DELETE FROM task_stall_nudges WHERE task_id = NEW.id;
END;
