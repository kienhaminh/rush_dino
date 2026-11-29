-- CLI fixtures (ADR 0055): an Experiment input's answers for the `rushdino` commands its
-- Trials run, and the record of the calls each Trial made with the expected ones it missed.
ALTER TABLE experiment_inputs ADD COLUMN cli_fixtures_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE trials ADD COLUMN cli_json TEXT;
