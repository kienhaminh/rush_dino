-- Event triggers and gap-driven quarantined web research (docs/features/memory.md, docs/features/team.md).
-- Adds `event_triggers`, `event_trigger_deliveries`, `dream_learning_agenda`, and `dream_research_briefs`
-- enforcing strict `third_party` provenance separation on external web research outputs.

CREATE TABLE event_triggers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  target_bot_id TEXT NOT NULL,
  source TEXT NOT NULL,
  event_filter TEXT NOT NULL DEFAULT '*',
  prompt_template TEXT NOT NULL,
  trust_level TEXT NOT NULL DEFAULT 'external' CHECK (trust_level IN ('operator', 'external')),
  cooldown_seconds INTEGER NOT NULL DEFAULT 0 CHECK (cooldown_seconds >= 0),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  last_fired_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_event_triggers_bot ON event_triggers(target_bot_id, enabled);

CREATE TABLE event_trigger_deliveries (
  id TEXT PRIMARY KEY,
  trigger_id TEXT NOT NULL REFERENCES event_triggers(id) ON DELETE CASCADE,
  event_type TEXT NOT NULL,
  dedupe_key TEXT,
  status TEXT NOT NULL CHECK (status IN ('dispatched', 'filtered', 'cooldown', 'deduped', 'blocked')),
  message_id TEXT,
  detail TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_event_trigger_deliveries_trigger
  ON event_trigger_deliveries(trigger_id, created_at DESC);
CREATE INDEX idx_event_trigger_deliveries_dedupe
  ON event_trigger_deliveries(trigger_id, dedupe_key)
  WHERE dedupe_key IS NOT NULL;

CREATE TABLE dream_learning_agenda (
  id TEXT PRIMARY KEY,
  gap_key TEXT NOT NULL UNIQUE,
  target_scope TEXT NOT NULL,
  query TEXT NOT NULL,
  summary TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  occurrence_count INTEGER NOT NULL DEFAULT 2,
  priority INTEGER NOT NULL DEFAULT 1,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'researched', 'dismissed', 'failed')),
  brief_id TEXT,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_dream_learning_agenda_status
  ON dream_learning_agenda(status, priority DESC, updated_at ASC);

CREATE TABLE dream_research_briefs (
  id TEXT PRIMARY KEY,
  agenda_id TEXT NOT NULL REFERENCES dream_learning_agenda(id) ON DELETE CASCADE,
  dream_id TEXT NOT NULL,
  provenance TEXT NOT NULL DEFAULT 'third_party' CHECK (provenance = 'third_party'),
  target_scope TEXT NOT NULL,
  query TEXT NOT NULL,
  summary TEXT NOT NULL,
  sources_json TEXT NOT NULL,
  lint_status TEXT NOT NULL CHECK (lint_status IN ('passed', 'flagged')),
  lint_findings_json TEXT NOT NULL DEFAULT '[]',
  proposal_id TEXT,
  freshness_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_dream_research_briefs_created ON dream_research_briefs(created_at DESC);
