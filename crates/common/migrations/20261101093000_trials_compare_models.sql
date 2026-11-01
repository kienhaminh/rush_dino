-- Trials compare models only (ADR 0007, revised): an Experiment keeps a list of models and every
-- Trial runs the current harness with one of them. Drops Variants (prompt, skill, tool and
-- compaction overrides), operator verdicts, blind judgements and Variant promotions. A Trial
-- records the model it ran and the Epoch it was bound to; an existing Trial takes both from
-- its Variant, and an Experiment's models are its active Variants' models.
DROP TABLE variant_promotions;
DROP TABLE trial_judgements;
DROP TABLE trial_verdicts;

CREATE TABLE experiment_models (
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  position INTEGER NOT NULL,
  profile_id TEXT NOT NULL,
  model TEXT NOT NULL,
  PRIMARY KEY (experiment_id, profile_id, model)
);

INSERT OR IGNORE INTO experiment_models (experiment_id, position, profile_id, model)
SELECT l.experiment_id,
       ROW_NUMBER() OVER (PARTITION BY l.experiment_id ORDER BY l.added_at, v.id) - 1,
       json_extract(v.spec_json, '$.model.profileId'),
       json_extract(v.spec_json, '$.model.model')
FROM experiment_variants l
JOIN variants v ON v.id = l.variant_id
WHERE l.archived_at IS NULL;

CREATE TABLE trials_models (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  profile_id TEXT NOT NULL,
  model TEXT NOT NULL,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  repeat_index INTEGER NOT NULL,
  conversation_id TEXT NOT NULL,
  trace_id TEXT NOT NULL,
  workspace_path TEXT,
  status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'failed', 'stopped')),
  output TEXT,
  error TEXT,
  cli_json TEXT,
  created_at TEXT NOT NULL,
  started_at TEXT,
  finished_at TEXT
);

INSERT INTO trials_models (id, experiment_id, input_id, profile_id, model, epoch_id, repeat_index,
  conversation_id, trace_id, workspace_path, status, output, error, cli_json, created_at,
  started_at, finished_at)
SELECT t.id, t.experiment_id, t.input_id,
       json_extract(v.spec_json, '$.model.profileId'),
       json_extract(v.spec_json, '$.model.model'),
       v.epoch_id, t.repeat_index, t.conversation_id, t.trace_id, t.workspace_path, t.status,
       t.output, t.error, t.cli_json, t.created_at, t.started_at, t.finished_at
FROM trials t
JOIN variants v ON v.id = t.variant_id;

CREATE TABLE trial_applies_models (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  trial_id TEXT NOT NULL REFERENCES trials_models(id),
  target_path TEXT NOT NULL,
  report_json TEXT NOT NULL,
  applied_at TEXT NOT NULL
);

INSERT INTO trial_applies_models (id, experiment_id, trial_id, target_path, report_json, applied_at)
SELECT a.id, a.experiment_id, a.trial_id, a.target_path, a.report_json, a.applied_at
FROM trial_applies a
WHERE a.trial_id IN (SELECT id FROM trials_models);

DROP TABLE trial_applies;
DROP TABLE trials;
DROP TABLE experiment_variants;
DROP TABLE variants;

ALTER TABLE trials_models RENAME TO trials;
ALTER TABLE trial_applies_models RENAME TO trial_applies;

CREATE INDEX idx_trials_input ON trials(input_id, profile_id, model, repeat_index);
CREATE INDEX idx_trial_applies_experiment ON trial_applies(experiment_id, applied_at);
