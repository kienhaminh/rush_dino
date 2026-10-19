-- Dreams read the questions team agents asked Main (ADR 0035, #320): `question_sequence` is the
-- last `main_questions.sequence` a scope's dreams recorded as an Observation, written in the
-- transaction that appends it.
ALTER TABLE dream_checkpoints ADD COLUMN question_sequence INTEGER NOT NULL DEFAULT 0;
