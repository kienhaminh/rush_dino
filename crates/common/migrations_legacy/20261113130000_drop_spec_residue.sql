-- Removes what the retired Specs and Library left in the schema (ADR 0102): the
-- Issues table, which nothing writes since Spec drift went, and the Library
-- documents a Task idea named.
DROP TABLE issues;

DROP TRIGGER task_preparations_idea_immutable;
ALTER TABLE task_preparations DROP COLUMN context_json;
CREATE TRIGGER task_preparations_idea_immutable
BEFORE UPDATE OF task_id, owner_id, idea, created_at ON task_preparations
BEGIN SELECT RAISE(ABORT, 'Task preparation idea is immutable'); END;
