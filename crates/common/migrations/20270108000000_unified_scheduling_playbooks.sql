-- Phase 1: Unified scheduling, playbooks, and one-shot check-ins on agent_loops.

ALTER TABLE agent_loops ADD COLUMN schedule_kind TEXT NOT NULL DEFAULT 'recurring'
    CHECK (schedule_kind IN ('recurring', 'once'));
ALTER TABLE agent_loops ADD COLUMN run_at TEXT;
ALTER TABLE agent_loops ADD COLUMN delivery_mode TEXT NOT NULL DEFAULT 'new_thread'
    CHECK (delivery_mode IN ('new_thread', 'same_thread'));
ALTER TABLE agent_loops ADD COLUMN skill_name TEXT;
ALTER TABLE agent_loops ADD COLUMN playbook_settings_json TEXT;
ALTER TABLE agent_loops ADD COLUMN parent_loop_id TEXT;
ALTER TABLE agent_loops ADD COLUMN rearm_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_loops ADD COLUMN max_rearms INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_agent_loops_kind_enabled
    ON agent_loops(schedule_kind, enabled, next_run_at);
CREATE INDEX IF NOT EXISTS idx_agent_loops_origin_kind
    ON agent_loops(origin_chat_id, schedule_kind, enabled);
