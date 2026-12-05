-- A run's step plan, written by the bot through `update_plan` while the run is going: a JSON
-- array of {title, status} with status pending | in_progress | done. NULL until the bot plans.
ALTER TABLE runtime_runs ADD COLUMN plan_json TEXT;
