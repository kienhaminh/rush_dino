-- Freezes opt-in Auto policy at admission and the applied pair before inference (ADR 0103).
CREATE TABLE run_model_selections (
    run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
    snapshot_json TEXT NOT NULL,
    decision_json TEXT
);
