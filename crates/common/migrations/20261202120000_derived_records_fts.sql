CREATE VIRTUAL TABLE derived_records_fts USING fts5(
  text,
  subject,
  attribute,
  content = 'derived_records',
  content_rowid = 'rowid',
  tokenize = 'porter unicode61 remove_diacritics 2'
);

CREATE TRIGGER derived_records_fts_insert AFTER INSERT ON derived_records BEGIN
  INSERT INTO derived_records_fts(rowid, text, subject, attribute)
    VALUES (NEW.rowid, NEW.text, NEW.subject, NEW.attribute);
END;

CREATE TRIGGER derived_records_fts_delete AFTER DELETE ON derived_records BEGIN
  INSERT INTO derived_records_fts(derived_records_fts, rowid, text, subject, attribute)
    VALUES ('delete', OLD.rowid, OLD.text, OLD.subject, OLD.attribute);
END;

CREATE TRIGGER derived_records_fts_update AFTER UPDATE OF text, subject, attribute, rowid ON derived_records
WHEN OLD.text IS NOT NEW.text OR OLD.subject IS NOT NEW.subject OR OLD.attribute IS NOT NEW.attribute OR OLD.rowid IS NOT NEW.rowid
BEGIN
  INSERT INTO derived_records_fts(derived_records_fts, rowid, text, subject, attribute)
    VALUES ('delete', OLD.rowid, OLD.text, OLD.subject, OLD.attribute);
  INSERT INTO derived_records_fts(rowid, text, subject, attribute)
    VALUES (NEW.rowid, NEW.text, NEW.subject, NEW.attribute);
END;

INSERT INTO derived_records_fts(derived_records_fts) VALUES ('rebuild');
