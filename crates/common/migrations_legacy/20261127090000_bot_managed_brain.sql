-- Brain is bot-managed (docs/features/memory.md): the Dreamer applies every Memory, Guidance and
-- Pinned instruction change by itself, may delete a derived record or a Pinned instruction,
-- and keeps the removed text in the changelog.
--
-- `derived_records.status` accepts `deleted`: a tombstone whose text moved to the deleting
-- change, so the evidence, versions and measurements that reference it keep their row.
-- `dream_changes.operation` accepts `delete` and the Pinned instruction operations
-- `pin_rephrase`, `pin_retire` and `pin_delete`, which name their pin in `pin_id`.
-- `pinned_instructions.original_text` keeps the user's own words across the Dreamer's rewrites;
-- `deleted_at` marks a pin the Dreamer deleted, whose text then lives only in the changelog.
-- Changes still waiting for the operator's approval are dropped with their records: they were
-- never approved and passed only the checks of their day, so they apply again only when a later
-- dream finds new support for them. Their gate and any earlier reason are kept as the record
-- that they waited.
--
-- SQLite cannot alter a CHECK, so both tables are rebuilt, with the tables that reference them
-- (`derived_record_versions`, `guidance_measurements`, `dream_regression_cases`) set aside and
-- restored around the rebuild.
ALTER TABLE pinned_instructions ADD COLUMN original_text TEXT;
UPDATE pinned_instructions SET original_text = text;
ALTER TABLE pinned_instructions ADD COLUMN deleted_at TEXT;

CREATE TABLE derived_record_versions_kept AS SELECT * FROM derived_record_versions;
CREATE TABLE guidance_measurements_kept AS SELECT * FROM guidance_measurements;
CREATE TABLE dream_regression_cases_kept AS SELECT * FROM dream_regression_cases;
CREATE TABLE dream_changes_kept AS SELECT * FROM dream_changes;
DROP TABLE derived_record_versions;
DROP TABLE guidance_measurements;
DROP TABLE dream_regression_cases;
DROP TABLE dream_changes;

CREATE TABLE derived_records_next (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('memory', 'guidance')),
  subject TEXT NOT NULL,
  attribute TEXT NOT NULL,
  claim_scope TEXT NOT NULL,
  polarity TEXT NOT NULL CHECK (polarity IN ('positive', 'negative')),
  conditions TEXT NOT NULL DEFAULT '',
  target TEXT,
  tier TEXT NOT NULL DEFAULT 'short_term' CHECK (tier IN ('short_term', 'long_term')),
  text TEXT NOT NULL,
  qualifiers_json TEXT NOT NULL DEFAULT '[]',
  evidence_json TEXT NOT NULL DEFAULT '[]',
  status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'active', 'rejected', 'dropped', 'superseded', 'retired', 'deleted')),
  version INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  issue TEXT
);
INSERT INTO derived_records_next (id, scope, kind, subject, attribute, claim_scope, polarity,
  conditions, target, tier, text, qualifiers_json, evidence_json, status, version, created_at,
  updated_at, issue)
SELECT id, scope, kind, subject, attribute, claim_scope, polarity, conditions, target, tier, text,
  qualifiers_json, evidence_json, status, version, created_at, updated_at, issue
FROM derived_records ORDER BY rowid;
DROP TABLE derived_records;
ALTER TABLE derived_records_next RENAME TO derived_records;
CREATE INDEX idx_derived_records_key ON derived_records(scope, subject, attribute);

CREATE TABLE dream_changes (
  id TEXT PRIMARY KEY,
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  scope TEXT NOT NULL,
  operation TEXT NOT NULL CHECK (operation IN ('add', 'merge', 'split', 'rephrase', 'retire', 'return', 'delete', 'flag_conflict', 'reclassify', 'attach', 'near_collision', 'mark_outdated', 'repair_link', 'move', 'pin_rephrase', 'pin_retire', 'pin_delete')),
  record_id TEXT REFERENCES derived_records(id),
  inputs_json TEXT NOT NULL DEFAULT '[]',
  base_version INTEGER,
  text TEXT,
  detail_json TEXT NOT NULL DEFAULT '{}',
  evidence_json TEXT NOT NULL DEFAULT '[]',
  status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'applied', 'approved', 'rejected', 'dropped', 'logged')),
  reason TEXT,
  created_at TEXT NOT NULL,
  decided_at TEXT,
  gate TEXT CHECK (gate IN ('auto', 'approval')),
  gate_reason TEXT,
  undone_at TEXT,
  decided_by TEXT CHECK (decided_by IN ('operator', 'expiry')),
  pin_id TEXT REFERENCES pinned_instructions(id)
);
INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, inputs_json, base_version,
  text, detail_json, evidence_json, status, reason, created_at, decided_at, gate, gate_reason,
  undone_at, decided_by)
SELECT id, dream_id, scope, operation, record_id, inputs_json, base_version, text, detail_json,
  evidence_json, status, reason, created_at, decided_at, gate, gate_reason, undone_at, decided_by
FROM dream_changes_kept ORDER BY rowid;
CREATE INDEX idx_dream_changes_scope ON dream_changes(scope, created_at);

CREATE TABLE derived_record_versions (
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  version INTEGER NOT NULL,
  text TEXT NOT NULL,
  qualifiers_json TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  change_id TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (record_id, version)
);
INSERT INTO derived_record_versions (record_id, version, text, qualifiers_json, evidence_json,
  change_id, created_at)
SELECT record_id, version, text, qualifiers_json, evidence_json, change_id, created_at
FROM derived_record_versions_kept ORDER BY rowid;

CREATE TABLE guidance_measurements (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  admission_id TEXT,
  conversation_id TEXT NOT NULL,
  reply_message_id TEXT NOT NULL,
  epoch_id TEXT,
  request TEXT NOT NULL,
  opportunity INTEGER NOT NULL CHECK (opportunity IN (0, 1)),
  complied INTEGER NOT NULL CHECK (complied IN (0, 1)),
  harm INTEGER NOT NULL CHECK (harm IN (0, 1)),
  flagged INTEGER NOT NULL CHECK (flagged IN (0, 1)),
  correction_id TEXT,
  labeled_opportunity INTEGER CHECK (labeled_opportunity IN (0, 1)),
  labeled_complied INTEGER CHECK (labeled_complied IN (0, 1)),
  labeled_at TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (record_id, reply_message_id)
);
INSERT INTO guidance_measurements (id, record_id, dream_id, admission_id, conversation_id,
  reply_message_id, epoch_id, request, opportunity, complied, harm, flagged, correction_id,
  labeled_opportunity, labeled_complied, labeled_at, created_at)
SELECT id, record_id, dream_id, admission_id, conversation_id, reply_message_id, epoch_id, request,
  opportunity, complied, harm, flagged, correction_id, labeled_opportunity, labeled_complied,
  labeled_at, created_at
FROM guidance_measurements_kept ORDER BY rowid;
CREATE INDEX idx_guidance_measurements_record ON guidance_measurements(record_id, created_at);

CREATE TABLE dream_regression_cases (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  change_id TEXT NOT NULL REFERENCES dream_changes(id),
  episode TEXT NOT NULL,
  applies INTEGER NOT NULL CHECK (applies IN (0, 1)),
  model TEXT NOT NULL,
  created_at TEXT NOT NULL,
  passed INTEGER NOT NULL DEFAULT 1 CHECK (passed IN (0, 1))
);
INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, created_at,
  passed)
SELECT id, record_id, change_id, episode, applies, model, created_at, passed
FROM dream_regression_cases_kept ORDER BY rowid;

DROP TABLE derived_record_versions_kept;
DROP TABLE guidance_measurements_kept;
DROP TABLE dream_regression_cases_kept;
DROP TABLE dream_changes_kept;

UPDATE derived_records SET status = 'dropped', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE status = 'proposed';
UPDATE dream_changes SET status = 'dropped',
  reason = COALESCE(reason || '; ', '') || 'never approved; the Dreamer now applies changes by itself and writes it again only on new support'
WHERE status = 'proposed';
