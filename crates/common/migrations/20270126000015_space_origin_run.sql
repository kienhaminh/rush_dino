-- Correlate a direct writer's device receipt with its Board handoff.
-- Existing jobs have no proven source run and cannot be inferred from timestamps.
ALTER TABLE space_local_jobs ADD COLUMN origin_run_id TEXT;
CREATE INDEX space_jobs_origin ON space_local_jobs(origin_run_id)
    WHERE origin_run_id IS NOT NULL;
