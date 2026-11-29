-- When the user gave each pinned instruction (ADR 0035, #314). Jev's judgment of an older
-- follow-up can finish after a newer pin on the same claim key was made: the newer pin stays
-- active and the older is stored already superseded by it. An edit counts as given then.
-- Rows made before this migration were given when they were created.
ALTER TABLE pinned_instructions ADD COLUMN instructed_at TEXT;
UPDATE pinned_instructions SET instructed_at = created_at;
