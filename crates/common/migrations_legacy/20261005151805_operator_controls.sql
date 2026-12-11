CREATE TABLE kill_switch (
  singleton INTEGER PRIMARY KEY NOT NULL CHECK (singleton = 1),
  engaged INTEGER NOT NULL CHECK (engaged IN (0, 1)),
  changed_by TEXT NOT NULL,
  changed_at TEXT NOT NULL
);

CREATE TABLE auto_pause (
  item_kind TEXT NOT NULL CHECK (item_kind IN ('cron_job', 'agent')),
  item_id TEXT NOT NULL,
  consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
  failing_run_ids TEXT NOT NULL DEFAULT '[]',
  paused_reason TEXT CHECK (paused_reason IS NULL OR paused_reason = 'auto_paused_failures'),
  paused_at TEXT,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (item_kind, item_id)
);
