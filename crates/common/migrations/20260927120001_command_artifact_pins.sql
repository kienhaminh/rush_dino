-- Open recovery and Issue references keep an artifact past its expiry.
CREATE TABLE command_artifact_pins (
  artifact_id TEXT NOT NULL REFERENCES command_artifacts(id),
  kind TEXT NOT NULL CHECK (kind IN ('recovery', 'issue')),
  reference TEXT NOT NULL,
  created_at TEXT NOT NULL,
  released_at TEXT,
  PRIMARY KEY (artifact_id, kind, reference)
);
