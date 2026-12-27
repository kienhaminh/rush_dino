-- Drops retired Kanban Board, task notes, confirmations, grants, evidence, document reviews, and retention tables/triggers.
DROP TRIGGER IF EXISTS task_operator_question;
DROP TRIGGER IF EXISTS task_operator_reply;
DROP TRIGGER IF EXISTS count_deleted_completion;
DROP TRIGGER IF EXISTS task_confirmation_reset;
DROP TRIGGER IF EXISTS task_unarchive;

DROP TABLE IF EXISTS bot_task_confirmations;
DROP TABLE IF EXISTS bot_task_notes;
DROP TABLE IF EXISTS task_evidence;
DROP TABLE IF EXISTS board_grants;
DROP TABLE IF EXISTS document_reviews;
DROP TABLE IF EXISTS bot_tasks;
DROP TABLE IF EXISTS task_retention_policy;
DROP TABLE IF EXISTS deleted_task_counts;
