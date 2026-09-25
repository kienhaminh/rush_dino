-- The process orchestration pilot is gone. Workflow graphs keep the shared
-- Work, receipt, event and budget tables; pilot-only execution state is dropped.
-- Children first so foreign keys never point at a dropped parent.
DROP TABLE IF EXISTS orchestration_candidates;
DROP TABLE IF EXISTS orchestration_coding_attempts;
DROP TABLE IF EXISTS orchestration_worktrees;
DROP TABLE IF EXISTS orchestration_result_archives;
DROP TABLE IF EXISTS orchestration_cancellations;
DROP TABLE IF EXISTS orchestration_runs;
DROP TABLE IF EXISTS orchestration_revisions;
DROP TABLE IF EXISTS orchestration_planning_attempts;
DROP TABLE IF EXISTS orchestration_work_bindings;
DROP TABLE IF EXISTS orchestration_probe_setups;
DROP TABLE IF EXISTS orchestration_invocations;
