-- Wave 2: retire in-app evals & hill-climbing and context_handoffs tables.
-- Confirmed via sqlite_master that no triggers or views reference these tables.

-- Retire in-app evals & hill-climbing tables
DROP TABLE IF EXISTS eval_iterations;
DROP TABLE IF EXISTS eval_runs;
DROP TABLE IF EXISTS eval_prompt_versions;
DROP TABLE IF EXISTS eval_suites;

-- Retire context_handoffs tables (child tables first)
DROP TABLE IF EXISTS context_handoff_run_events;
DROP TABLE IF EXISTS context_handoff_source_grants;
DROP TABLE IF EXISTS context_handoff_snapshot_revisions;
DROP TABLE IF EXISTS context_handoff_snapshots;
DROP TABLE IF EXISTS context_handoff_operations;
DROP TABLE IF EXISTS context_handoff_revisions;
DROP TABLE IF EXISTS context_handoffs;
