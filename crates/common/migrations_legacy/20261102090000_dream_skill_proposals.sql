-- Review-only skill proposals from scoped dream Observations; no row applies a skill edit.
CREATE TABLE dream_skill_proposals (
  id TEXT PRIMARY KEY,
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  scope TEXT NOT NULL,
  skill TEXT NOT NULL CHECK (skill = 'handoff'),
  base_hash TEXT NOT NULL,
  candidate TEXT NOT NULL,
  diff TEXT NOT NULL,
  rationale TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  through_sequence INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('proposed', 'acknowledged', 'dismissed')),
  created_at TEXT NOT NULL,
  decided_at TEXT
);
CREATE INDEX idx_dream_skill_proposals_scope ON dream_skill_proposals(scope, created_at);
CREATE UNIQUE INDEX idx_dream_skill_proposal_pending ON dream_skill_proposals(scope, skill) WHERE status = 'proposed';

-- Failed proposal calls leave this checkpoint unchanged for a later scheduled dream.
CREATE TABLE dream_skill_checkpoints (
  scope TEXT NOT NULL,
  skill TEXT NOT NULL CHECK (skill = 'handoff'),
  through_sequence INTEGER NOT NULL,
  PRIMARY KEY (scope, skill)
);

-- Evidence too large for the configured proposal budget stays auditable when a batch advances.
CREATE TABLE dream_skill_skipped_observations (
  scope TEXT NOT NULL,
  skill TEXT NOT NULL,
  observation_id TEXT NOT NULL REFERENCES observations(id),
  reason TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (scope, skill, observation_id)
);
