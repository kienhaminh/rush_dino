-- A bot is also paused when the sandbox refused its requests to widen it several times in a row
-- ('auto_paused_boundary'). SQLite cannot change a CHECK in place, so the table is rebuilt with
-- its rows.
CREATE TABLE auto_pause_next (
  item_kind TEXT NOT NULL CHECK (item_kind IN ('cron_job', 'agent')),
  item_id TEXT NOT NULL,
  consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
  failing_run_ids TEXT NOT NULL DEFAULT '[]',
  paused_reason TEXT CHECK (
    paused_reason IS NULL
    OR paused_reason IN ('auto_paused_failures', 'auto_paused_boundary')
  ),
  paused_at TEXT,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (item_kind, item_id)
);
INSERT INTO auto_pause_next
  (item_kind, item_id, consecutive_failures, failing_run_ids, paused_reason, paused_at, updated_at)
SELECT item_kind, item_id, consecutive_failures, failing_run_ids, paused_reason, paused_at, updated_at
FROM auto_pause;
DROP TABLE auto_pause;
ALTER TABLE auto_pause_next RENAME TO auto_pause;
