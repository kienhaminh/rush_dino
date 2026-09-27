-- Session input, committed with its sequence before it is sent. A pending
-- row is resent with the same sequence; the Supervisor applies each once.
CREATE TABLE command_execution_inputs (
  execution_id TEXT NOT NULL REFERENCES command_executions(id),
  sequence INTEGER NOT NULL CHECK (sequence > 0),
  request_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'delivered', 'rejected')),
  data BLOB NOT NULL,
  sha256 TEXT NOT NULL,
  close_input INTEGER NOT NULL CHECK (close_input IN (0, 1)),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  PRIMARY KEY (execution_id, request_id)
);
CREATE UNIQUE INDEX idx_command_execution_inputs_sequence
  ON command_execution_inputs(execution_id, sequence) WHERE state != 'rejected';
