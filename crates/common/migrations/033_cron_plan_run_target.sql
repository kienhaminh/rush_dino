-- Cron Work targets are now Plan targets.
UPDATE cron_jobs
SET target_kind = 'plan_run',
    target_payload = json_set(
        json_remove(target_payload, '$.work_id'),
        '$.kind', 'plan_run',
        '$.plan_id', json_extract(target_payload, '$.work_id')
    )
WHERE target_kind = 'work_run';
