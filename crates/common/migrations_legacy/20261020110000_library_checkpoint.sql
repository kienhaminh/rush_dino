-- The Library stage of a Project dream keeps its own checkpoint (ADR 0035, #319):
-- `library_sequence` is the last Observation it finished with. It moves only with a batch whose
-- changes were all written, so Observations of a dream that stopped at its bound or budget, or
-- whose Library stage failed, reach the Library in a later dream. Existing scopes start where
-- their consolidation stopped.
ALTER TABLE dream_checkpoints ADD COLUMN library_sequence INTEGER NOT NULL DEFAULT 0;
UPDATE dream_checkpoints SET library_sequence = observation_sequence;
