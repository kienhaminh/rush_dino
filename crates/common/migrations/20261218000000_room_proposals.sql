-- Keep the proposal-only flag on historical rooms. Existing rooms default to ordinary execution.
ALTER TABLE team_rooms ADD COLUMN proposal_only INTEGER NOT NULL DEFAULT 0 CHECK (proposal_only IN (0, 1));
