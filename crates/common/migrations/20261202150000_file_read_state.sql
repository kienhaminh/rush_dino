CREATE TABLE file_read_state (
  session_key TEXT NOT NULL,
  path TEXT NOT NULL,
  hash BLOB NOT NULL,
  modified_secs INTEGER,
  modified_nanos INTEGER,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (session_key, path)
);

CREATE INDEX idx_file_read_state_updated ON file_read_state(updated_at);
