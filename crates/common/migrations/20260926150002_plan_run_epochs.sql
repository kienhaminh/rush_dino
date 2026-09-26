-- The Epoch a Plan run is bound to; written once and kept until the run ends.
CREATE TABLE plan_run_epochs (
  plan_id TEXT PRIMARY KEY,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL
);
