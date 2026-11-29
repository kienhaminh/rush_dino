DROP TRIGGER messages_fts_update;
CREATE TRIGGER messages_fts_update AFTER UPDATE OF content, rowid ON messages
WHEN OLD.content IS NOT NEW.content OR OLD.rowid IS NOT NEW.rowid
BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
    VALUES ('delete', OLD.rowid, OLD.content);
  INSERT INTO messages_fts(rowid, content) VALUES (NEW.rowid, NEW.content);
END;

-- Merge segments accumulated by the original backfill and incremental writes.
INSERT INTO messages_fts(messages_fts) VALUES ('optimize');
