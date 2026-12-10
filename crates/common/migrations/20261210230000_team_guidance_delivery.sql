-- Only team rules reviewed for collective use may enter every bot's prompt.
-- Existing team rows predate that review and retain their original audience.
ALTER TABLE derived_records ADD COLUMN team_delivery_eligible INTEGER NOT NULL DEFAULT 0
    CHECK (team_delivery_eligible IN (0, 1));
