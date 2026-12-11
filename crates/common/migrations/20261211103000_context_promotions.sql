-- A promotion is bound to one Memory snapshot; rejecting it remains durable across dreams.
CREATE TABLE context_promotions (
    id TEXT PRIMARY KEY,
    dream_id TEXT NOT NULL REFERENCES dream_runs(id),
    record_id TEXT NOT NULL REFERENCES derived_records(id),
    base_version INTEGER NOT NULL,
    space_id TEXT NOT NULL REFERENCES spaces(id),
    text TEXT NOT NULL,
    evidence_json TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending','applied','rejected','undone')),
    page_id TEXT,
    revision_id TEXT,
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(record_id, base_version, evidence_json, text)
);
