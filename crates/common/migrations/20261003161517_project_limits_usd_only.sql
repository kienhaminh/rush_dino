DELETE FROM project_limits WHERE daily_usd IS NULL;
ALTER TABLE project_limits DROP COLUMN daily_tokens;
