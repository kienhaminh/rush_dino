-- Experiments (with Trials and Suites), the Project Library index, Specs and the knowledge
-- graph are removed (ADR 0102). Drops their tables and the Library checkpoint of Dreaming;
-- their rows are development data and are not preserved.
DROP TABLE IF EXISTS trial_applies;
DROP TABLE IF EXISTS trial_web_cache;
DROP TABLE IF EXISTS trials;
DROP TABLE IF EXISTS suite_run_inputs;
DROP TABLE IF EXISTS suite_runs;
DROP TABLE IF EXISTS suite_schedules;
DROP TABLE IF EXISTS suite_web_fixtures;
DROP TABLE IF EXISTS suite_versions;
DROP TABLE IF EXISTS benchmark_suites;
DROP TABLE IF EXISTS experiment_models;
DROP TABLE IF EXISTS experiment_inputs;
DROP TABLE IF EXISTS experiments;

DROP TABLE IF EXISTS library_marks;
DROP TABLE IF EXISTS library_agent_writes;
DROP TABLE IF EXISTS library_fts;
DROP TABLE IF EXISTS library_files;

DROP TABLE IF EXISTS spec_revisions;
DROP TABLE IF EXISTS specs;

DROP TABLE IF EXISTS kg_ingestion_queue;
DROP TABLE IF EXISTS kg_relation_evidence;
DROP TABLE IF EXISTS kg_relations;
DROP TABLE IF EXISTS kg_sources;
DROP TABLE IF EXISTS kg_entities;

ALTER TABLE dream_checkpoints DROP COLUMN library_sequence;
