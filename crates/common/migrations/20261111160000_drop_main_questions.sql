-- ask_main is gone; team agents search Memory directly (ADR 0046, #320). Dreams no longer read
-- the question log or advance a question checkpoint.
DROP TABLE main_questions;

ALTER TABLE dream_checkpoints DROP COLUMN question_sequence;
