-- Wave 1: Retire redundant scheduling, trigger, follow-up, wait, and stall-nudge tables
-- and add compact per-bot heartbeat wake state (`bot_heartbeat_state`).

DROP TRIGGER IF EXISTS heartbeat_supersede_check;
DROP TRIGGER IF EXISTS heartbeat_block_check;
DROP TRIGGER IF EXISTS task_wait_note;
DROP TRIGGER IF EXISTS task_wait_delete;
DROP TRIGGER IF EXISTS task_wait_change;
DROP TRIGGER IF EXISTS task_stall_nudge_reset;

DROP TABLE IF EXISTS task_follow_up_checks;
DROP TABLE IF EXISTS task_follow_ups;
DROP TABLE IF EXISTS routine_goals;
DROP TABLE IF EXISTS event_trigger_deliveries;
DROP TABLE IF EXISTS event_trigger_receipts;
DROP TABLE IF EXISTS event_triggers;
DROP TABLE IF EXISTS telegram_scheduled_messages;
DROP TABLE IF EXISTS task_waits;
DROP TABLE IF EXISTS task_stall_nudges;

CREATE TABLE bot_heartbeat_state (
    bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    last_fingerprint TEXT,
    last_wake_at TEXT,
    last_outcome TEXT,
    consecutive_noops INTEGER NOT NULL DEFAULT 0,
    cooldown_until TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
