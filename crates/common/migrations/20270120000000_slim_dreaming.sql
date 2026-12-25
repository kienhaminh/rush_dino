-- Wave 3: slim dreaming to core Memory & Guidance consolidation.

-- Drop obsolete views referencing retired tables
DROP VIEW IF EXISTS dream_skill_review_queue;
DROP VIEW IF EXISTS dream_skill_support;

-- Drop obsolete triggers on or referencing retired tables
DROP TRIGGER IF EXISTS dream_archive_external_skill;
DROP TRIGGER IF EXISTS dream_archive_rollback;
DROP TRIGGER IF EXISTS dream_archive_skill_status;
DROP TRIGGER IF EXISTS dream_checkpoints_measured_after_message_delete;

-- Drop retired dreaming tables (children first)
DROP TABLE IF EXISTS dream_skill_skipped_observations;
DROP TABLE IF EXISTS dream_skill_checkpoints;
DROP TABLE IF EXISTS dream_skill_versions;
DROP TABLE IF EXISTS dream_skill_proposals;
DROP TABLE IF EXISTS dream_learning_agenda;
DROP TABLE IF EXISTS dream_research_briefs;
DROP TABLE IF EXISTS dream_sim_entries;
DROP TABLE IF EXISTS dream_calibration_checks;
DROP TABLE IF EXISTS dream_team_nominations;
DROP TABLE IF EXISTS guidance_measurements;
