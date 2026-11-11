-- ask_main is gone; team agents search Memory directly (ADR 0046, #320). Dreams no longer read
-- the question log or advance a question checkpoint. Dropping main_questions deletes any rows
-- still waiting for the user; that loss is accepted because nothing writes the log any more.
DROP TABLE main_questions;

ALTER TABLE dream_checkpoints DROP COLUMN question_sequence;
