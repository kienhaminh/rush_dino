-- ask_main is gone; team agents search Memory directly (ADR 0046, #320). Dreams no longer read
-- the question log or advance a question checkpoint. Preserve full questions already cited by
-- Observations for comprehension; their excerpts may be truncated. Unconverted log rows are lost.
-- The migration transaction backfills evidence only, then restores append-only enforcement.
DROP TRIGGER observations_no_update;

UPDATE observations AS observation
SET evidence_json = json_set(observation.evidence_json, '$.legacyQuestion', question.question)
FROM main_questions AS question
WHERE observation.source_id = 'question:' || question.id;

CREATE TRIGGER observations_no_update
BEFORE UPDATE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;

DROP TABLE main_questions;

ALTER TABLE dream_checkpoints DROP COLUMN question_sequence;
