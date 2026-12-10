-- Durable source metadata and chunks share SQLite backup and transaction boundaries.
CREATE TABLE context_hub_sources (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    written INTEGER NOT NULL DEFAULT 0,
    ready INTEGER NOT NULL DEFAULT 0,
    generation INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);
-- Resume and quota checks only need the outstanding uploads, even as the library grows.
CREATE INDEX context_hub_unfinished ON context_hub_sources(updated_at, size) WHERE ready = 0;
CREATE TABLE context_hub_pieces (
    source_id TEXT NOT NULL REFERENCES context_hub_sources(id) ON DELETE CASCADE,
    offset INTEGER NOT NULL,
    bytes BLOB NOT NULL,
    PRIMARY KEY (source_id, offset)
);
