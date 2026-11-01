-- Which dream extracted each Observation (ADR 0035). Observations stay append-only.
ALTER TABLE observations ADD COLUMN dream_id TEXT REFERENCES dream_runs(id);

CREATE INDEX idx_observations_dream ON observations(dream_id, sequence);
