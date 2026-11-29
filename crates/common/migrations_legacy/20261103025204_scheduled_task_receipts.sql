-- Preserve each admitted cron target and its Task identity for crash recovery.
ALTER TABLE cron_job_runs ADD COLUMN target_snapshot TEXT;
ALTER TABLE cron_job_runs ADD COLUMN task_id TEXT;
UPDATE cron_job_runs
SET target_snapshot = (SELECT target_payload FROM cron_jobs WHERE cron_jobs.id = cron_job_runs.job_id)
WHERE completed_at IS NULL;
