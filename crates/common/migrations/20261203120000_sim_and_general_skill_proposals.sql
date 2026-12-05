-- Self-Improvement Memory (SIM) ledger and generalized skill/SOP proposals (docs/features/memory.md).
-- Adds `dream_sim_entries` and removes the `handoff`-only restriction from `dream_skill_proposals`
-- and `dream_skill_checkpoints`, adding explicit `applied` status and `applied_at` timestamp.

CREATE TABLE dream_sim_entries (
  id TEXT PRIMARY KEY,
  dream_id TEXT REFERENCES dream_runs(id),
  change_id TEXT REFERENCES dream_changes(id),
  proposal_id TEXT,
  record_id TEXT REFERENCES derived_records(id),
  issue_key TEXT NOT NULL,
  target_scope TEXT NOT NULL,
  target_model TEXT NOT NULL,
  edit_diff TEXT NOT NULL,
  rationale TEXT NOT NULL DEFAULT '',
  predicted_effect TEXT NOT NULL DEFAULT '',
  observed_effect TEXT,
  status TEXT NOT NULL CHECK (status IN ('staged', 'applied', 'reverted', 'rejected', 'stale_model')),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_dream_sim_issue_target ON dream_sim_entries(issue_key, target_scope, created_at DESC);
CREATE INDEX idx_dream_sim_target_status ON dream_sim_entries(target_scope, status);
CREATE INDEX idx_dream_sim_record ON dream_sim_entries(record_id);

CREATE TABLE dream_skill_proposals_next (
  id TEXT PRIMARY KEY,
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  skill TEXT NOT NULL CHECK (length(trim(skill)) > 0),
  base_hash TEXT NOT NULL,
  candidate TEXT NOT NULL,
  diff TEXT NOT NULL,
  rationale TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  through_sequence INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('proposed', 'acknowledged', 'dismissed', 'applied')),
  created_at TEXT NOT NULL,
  decided_at TEXT,
  applied_at TEXT
);

INSERT INTO dream_skill_proposals_next (
  id, dream_id, skill, base_hash, candidate, diff, rationale, evidence_json, through_sequence, status, created_at, decided_at, applied_at
)
SELECT
  id, dream_id, skill, base_hash, candidate, diff, rationale, evidence_json, through_sequence, status, created_at, decided_at, NULL
FROM dream_skill_proposals;

DROP INDEX IF EXISTS idx_dream_skill_proposals_created;
DROP INDEX IF EXISTS idx_dream_skill_proposal_pending;
DROP TABLE dream_skill_proposals;
ALTER TABLE dream_skill_proposals_next RENAME TO dream_skill_proposals;
CREATE INDEX idx_dream_skill_proposals_created ON dream_skill_proposals(created_at);
CREATE UNIQUE INDEX idx_dream_skill_proposal_pending ON dream_skill_proposals(skill) WHERE status = 'proposed';

CREATE TABLE dream_skill_checkpoints_next (
  skill TEXT PRIMARY KEY CHECK (length(trim(skill)) > 0),
  through_sequence INTEGER NOT NULL
);

INSERT INTO dream_skill_checkpoints_next (skill, through_sequence)
SELECT skill, through_sequence
FROM dream_skill_checkpoints;

DROP TABLE dream_skill_checkpoints;
ALTER TABLE dream_skill_checkpoints_next RENAME TO dream_skill_checkpoints;
