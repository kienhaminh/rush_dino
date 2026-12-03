-- Drop the constant scope='global' partition column from Dream tables (ADR 0035).

DROP INDEX IF EXISTS idx_dream_runs_scope_started;
DROP INDEX IF EXISTS idx_dream_runs_one_running;
ALTER TABLE dream_runs DROP COLUMN scope;
CREATE INDEX idx_dream_runs_started ON dream_runs(started_at DESC);
CREATE UNIQUE INDEX idx_dream_runs_one_running ON dream_runs(status) WHERE status = 'running';

DROP INDEX IF EXISTS idx_dream_skill_proposals_scope;
DROP INDEX IF EXISTS idx_dream_skill_proposal_pending;
ALTER TABLE dream_skill_proposals DROP COLUMN scope;
CREATE INDEX idx_dream_skill_proposals_created ON dream_skill_proposals(created_at);
CREATE UNIQUE INDEX idx_dream_skill_proposal_pending ON dream_skill_proposals(skill) WHERE status = 'proposed';

DROP INDEX IF EXISTS idx_derived_records_key;
ALTER TABLE derived_records DROP COLUMN scope;
CREATE INDEX idx_derived_records_key ON derived_records(subject, attribute);

DROP INDEX IF EXISTS idx_dream_changes_scope;
ALTER TABLE dream_changes DROP COLUMN scope;
CREATE INDEX idx_dream_changes_created ON dream_changes(created_at);

CREATE TABLE dream_checkpoints_next (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  message_rowid INTEGER NOT NULL DEFAULT 0,
  tool_rowid INTEGER NOT NULL DEFAULT 0,
  observation_sequence INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL,
  measured_rowid INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO dream_checkpoints_next (
  singleton, message_rowid, tool_rowid, observation_sequence, updated_at, measured_rowid
)
SELECT 1, message_rowid, tool_rowid, observation_sequence, updated_at, measured_rowid
FROM dream_checkpoints
ORDER BY CASE WHEN scope = 'global' THEN 0 ELSE 1 END, updated_at DESC
LIMIT 1;
DROP TRIGGER IF EXISTS dream_checkpoints_after_message_delete;
DROP TRIGGER IF EXISTS dream_checkpoints_measured_after_message_delete;
DROP TABLE dream_checkpoints;
ALTER TABLE dream_checkpoints_next RENAME TO dream_checkpoints;
CREATE TRIGGER dream_checkpoints_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET message_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE message_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;
CREATE TRIGGER dream_checkpoints_measured_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET measured_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE measured_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;

CREATE TABLE dream_skill_checkpoints_next (
  skill TEXT PRIMARY KEY CHECK (skill = 'handoff'),
  through_sequence INTEGER NOT NULL
);
INSERT OR IGNORE INTO dream_skill_checkpoints_next (skill, through_sequence)
SELECT skill, MAX(through_sequence)
FROM dream_skill_checkpoints
GROUP BY skill;
DROP TABLE dream_skill_checkpoints;
ALTER TABLE dream_skill_checkpoints_next RENAME TO dream_skill_checkpoints;

CREATE TABLE dream_skill_skipped_observations_next (
  skill TEXT NOT NULL,
  observation_id TEXT NOT NULL REFERENCES observations(id),
  reason TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (skill, observation_id)
);
INSERT OR IGNORE INTO dream_skill_skipped_observations_next (
  skill, observation_id, reason, created_at
)
SELECT skill, observation_id, reason, MIN(created_at)
FROM dream_skill_skipped_observations
GROUP BY skill, observation_id;
DROP TABLE dream_skill_skipped_observations;
ALTER TABLE dream_skill_skipped_observations_next RENAME TO dream_skill_skipped_observations;
