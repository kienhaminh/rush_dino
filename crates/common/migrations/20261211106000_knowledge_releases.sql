-- Fixed portable Knowledge releases, reviewed revisions and import receipts.
CREATE TABLE knowledge_releases (
 space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE, id TEXT NOT NULL,
 manifest TEXT NOT NULL, archive BLOB NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 PRIMARY KEY(space_id,id)
);
CREATE TABLE knowledge_bundle_imports (
 id TEXT PRIMARY KEY, space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE
);
-- Bounded operator-triggered backfill can resume after shutdown or be repeated.
CREATE TABLE knowledge_index_progress (
    space_id TEXT PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
    after_path TEXT NOT NULL DEFAULT '', generation INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE knowledge_reviews (
 space_id TEXT NOT NULL, path TEXT NOT NULL, revision TEXT NOT NULL, verified_by TEXT NOT NULL,
 verified_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 PRIMARY KEY(space_id,path,revision,verified_by),
 FOREIGN KEY(space_id,path,revision) REFERENCES knowledge_revisions(space_id,path,revision)
);
