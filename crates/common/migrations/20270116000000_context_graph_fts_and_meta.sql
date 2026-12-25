-- Version counter for cached InMemoryGraph loading, FTS5 index over kg_nodes,
-- and snapshot creation index for retention pruning.
CREATE TABLE kg_meta (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    version INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO kg_meta (id, version) VALUES (1, 0);

CREATE TRIGGER kg_nodes_meta_ai AFTER INSERT ON kg_nodes BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;
CREATE TRIGGER kg_nodes_meta_au AFTER UPDATE ON kg_nodes BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;
CREATE TRIGGER kg_nodes_meta_ad AFTER DELETE ON kg_nodes BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER kg_edges_meta_ai AFTER INSERT ON kg_edges BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;
CREATE TRIGGER kg_edges_meta_au AFTER UPDATE ON kg_edges BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;
CREATE TRIGGER kg_edges_meta_ad AFTER DELETE ON kg_edges BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE VIRTUAL TABLE kg_nodes_fts USING fts5(
    id,
    summary,
    content = 'kg_nodes',
    content_rowid = 'rowid',
    tokenize = 'porter unicode61 remove_diacritics 2'
);

CREATE TRIGGER kg_nodes_fts_ai AFTER INSERT ON kg_nodes BEGIN
    INSERT INTO kg_nodes_fts(rowid, id, summary)
        VALUES (NEW.rowid, NEW.id, NEW.summary);
END;
CREATE TRIGGER kg_nodes_fts_ad AFTER DELETE ON kg_nodes BEGIN
    INSERT INTO kg_nodes_fts(kg_nodes_fts, rowid, id, summary)
        VALUES ('delete', OLD.rowid, OLD.id, OLD.summary);
END;
CREATE TRIGGER kg_nodes_fts_au AFTER UPDATE OF id, summary, rowid ON kg_nodes
WHEN OLD.id IS NOT NEW.id OR OLD.summary IS NOT NEW.summary OR OLD.rowid IS NOT NEW.rowid
BEGIN
    INSERT INTO kg_nodes_fts(kg_nodes_fts, rowid, id, summary)
        VALUES ('delete', OLD.rowid, OLD.id, OLD.summary);
    INSERT INTO kg_nodes_fts(rowid, id, summary)
        VALUES (NEW.rowid, NEW.id, NEW.summary);
END;

INSERT INTO kg_nodes_fts(kg_nodes_fts) VALUES('rebuild');

CREATE INDEX kg_map_snapshots_created ON kg_map_snapshots(created_at);
