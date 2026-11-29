-- Retires cron: scheduled agent turns, their runs, and the trace attribution only cron wrote.
DROP TRIGGER IF EXISTS update_gate_cron_job_runs_insert;
DROP TRIGGER IF EXISTS update_gate_cron_job_runs_update;
DROP TABLE IF EXISTS cron_job_runs;
DROP TABLE IF EXISTS cron_jobs;

DELETE FROM auto_pause WHERE item_kind = 'cron_job';
ALTER TABLE trace_spans DROP COLUMN cron_job_id;
