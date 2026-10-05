CREATE TABLE kg_sources (
  id TEXT PRIMARY KEY,
  source_type TEXT NOT NULL,
  source_ref TEXT NOT NULL,
  content_hash TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
  UNIQUE(source_type, source_ref)
);

CREATE INDEX idx_kg_sources_project ON kg_sources(project_id);

CREATE TABLE kg_entities (
  id TEXT PRIMARY KEY,
  canonical_name TEXT NOT NULL,
  normalized_name TEXT NOT NULL UNIQUE,
  entity_type TEXT,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL
);

CREATE TABLE kg_relations (
  id TEXT PRIMARY KEY,
  subject_entity_id TEXT NOT NULL REFERENCES kg_entities(id) ON DELETE CASCADE,
  predicate TEXT NOT NULL,
  object_entity_id TEXT NOT NULL REFERENCES kg_entities(id) ON DELETE CASCADE,
  confidence REAL NOT NULL,
  support_count INTEGER NOT NULL,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  UNIQUE(subject_entity_id, predicate, object_entity_id)
);

CREATE INDEX idx_kg_relations_last_seen ON kg_relations(last_seen_at DESC);

CREATE TABLE kg_relation_evidence (
  id TEXT PRIMARY KEY,
  relation_id TEXT NOT NULL REFERENCES kg_relations(id) ON DELETE CASCADE,
  source_id TEXT NOT NULL REFERENCES kg_sources(id) ON DELETE CASCADE,
  snippet TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_kg_evidence_relation ON kg_relation_evidence(relation_id);

CREATE TABLE library_files (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  root TEXT NOT NULL,
  size INTEGER NOT NULL,
  mtime_ns INTEGER NOT NULL,
  hash TEXT NOT NULL,
  indexed_at TEXT NOT NULL,
  PRIMARY KEY (project_id, path)
);

CREATE VIRTUAL TABLE library_fts USING fts5 (
  project_id UNINDEXED,
  path UNINDEXED,
  content,
  tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE library_pins (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  pinned_at TEXT NOT NULL,
  PRIMARY KEY (project_id, path)
);
