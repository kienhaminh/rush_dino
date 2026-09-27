-- The disposition an operator reconciliation settled an unknown execution with.
ALTER TABLE command_executions ADD COLUMN outcome TEXT
  CHECK (outcome IS NULL OR outcome IN ('confirmed_success', 'confirmed_failure', 'abandoned_unknown'));
