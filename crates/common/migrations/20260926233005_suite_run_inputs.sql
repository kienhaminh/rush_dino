-- The Experiment input each suite input became in a run.
CREATE TABLE suite_run_inputs (
  run_id TEXT NOT NULL REFERENCES suite_runs(id),
  position INTEGER NOT NULL,
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  PRIMARY KEY (run_id, position)
);

CREATE INDEX idx_suite_run_inputs_input ON suite_run_inputs(input_id);
