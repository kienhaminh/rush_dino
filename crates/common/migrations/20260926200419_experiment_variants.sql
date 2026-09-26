-- Variants an Experiment compares, under the operator's label.
CREATE TABLE experiment_variants (
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  variant_id TEXT NOT NULL REFERENCES variants(id),
  name TEXT NOT NULL,
  added_at TEXT NOT NULL,
  archived_at TEXT,
  PRIMARY KEY (experiment_id, variant_id)
);
