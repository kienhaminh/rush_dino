-- Each pinned check a verification evaluated, bound to its command digest,
-- evaluator, criteria version, execution, evidence and snapshot digest.
CREATE TABLE command_verification_checks (
  verification_id TEXT NOT NULL REFERENCES command_verifications(id),
  check_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  criterion TEXT NOT NULL,
  evaluator TEXT NOT NULL CHECK (evaluator IN ('deterministic', 'semantic')),
  criteria_version INTEGER NOT NULL,
  command_sha256 TEXT,
  workspace_id TEXT,
  snapshot_id TEXT REFERENCES command_workspace_snapshots(id),
  snapshot_sha256 TEXT,
  execution_id TEXT,
  invocation_id TEXT,
  result TEXT NOT NULL CHECK (result IN ('running', 'passed', 'failed', 'incomplete', 'unavailable')),
  exit_code INTEGER,
  detail TEXT,
  evidence_artifact_id TEXT REFERENCES command_artifacts(id),
  started_at TEXT NOT NULL,
  finished_at TEXT,
  PRIMARY KEY (verification_id, check_id)
);
CREATE TRIGGER command_verification_checks_settled BEFORE UPDATE ON command_verification_checks
WHEN OLD.result != 'running'
BEGIN
  SELECT RAISE(ABORT, 'settled check results are immutable');
END;
