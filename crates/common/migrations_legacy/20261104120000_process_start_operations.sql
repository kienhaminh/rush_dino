-- Record agent CLI process-start operations to prevent duplicate launches across reconnects.
CREATE TABLE process_start_operations (
  operation_id TEXT PRIMARY KEY,
  caller_json TEXT NOT NULL,
  request_json TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'claimed', 'done', 'failed')),
  result_json TEXT
);
