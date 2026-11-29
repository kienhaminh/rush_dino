ALTER TABLE workflow_attempts
  ADD COLUMN node_validation_json TEXT
  CHECK (node_validation_json IS NULL OR json_valid(node_validation_json));
