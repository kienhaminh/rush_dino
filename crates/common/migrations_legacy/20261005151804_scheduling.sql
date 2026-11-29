CREATE TABLE cron_jobs (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  schedule_kind TEXT NOT NULL,
  schedule_payload TEXT NOT NULL,
  timezone TEXT,
  target_kind TEXT NOT NULL,
  target_payload TEXT NOT NULL,
  work_id TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  reentrant INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'active',
  last_run_at TEXT,
  next_run_at TEXT,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_cron_jobs_next_run ON cron_jobs(enabled, next_run_at);

CREATE TABLE cron_job_runs (
  id TEXT PRIMARY KEY,
  job_id TEXT NOT NULL REFERENCES cron_jobs(id) ON DELETE CASCADE,
  status TEXT NOT NULL,
  trigger_kind TEXT NOT NULL,
  summary TEXT,
  error TEXT,
  session_id TEXT,
  work_id TEXT,
  started_at TEXT NOT NULL,
  completed_at TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_cron_job_runs_job_started
  ON cron_job_runs(job_id, started_at DESC);
