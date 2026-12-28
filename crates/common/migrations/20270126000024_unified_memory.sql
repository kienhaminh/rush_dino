-- Operator pins keep their existing source checks, supersession links and budgets.
-- Bot-written material has no authority to mutate them, even in shared scopes.
CREATE TABLE memory_lessons (
    id TEXT PRIMARY KEY NOT NULL,
    scope TEXT NOT NULL CHECK (scope='general' OR scope GLOB 'bot:?*' OR scope GLOB 'space:?*' OR scope GLOB 'conversation:?*'),
    owner TEXT NOT NULL CHECK (length(owner)>0),
    content TEXT NOT NULL,
    attribute TEXT NOT NULL DEFAULT '',
    provenance TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_at TEXT NOT NULL,
    removed_at TEXT
);
CREATE INDEX memory_lessons_live ON memory_lessons(scope, updated_at DESC) WHERE removed_at IS NULL;
CREATE TABLE memory_lesson_versions (
    id TEXT NOT NULL REFERENCES memory_lessons(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    content TEXT NOT NULL,
    attribute TEXT NOT NULL,
    provenance TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    removed_at TEXT,
    PRIMARY KEY(id,version)
);
CREATE TRIGGER memory_lesson_revision BEFORE UPDATE ON memory_lessons BEGIN
    SELECT CASE WHEN NEW.owner<>OLD.owner OR NEW.scope<>OLD.scope OR NEW.id<>OLD.id OR NEW.version<>OLD.version+1
        THEN RAISE(ABORT,'invalid memory revision') END;
    INSERT INTO memory_lesson_versions VALUES
        (OLD.id,OLD.version,OLD.content,OLD.attribute,OLD.provenance,OLD.updated_at,OLD.removed_at);
END;

-- Import only live material. Keep evidence, previous revisions and old task logs
-- intact in their original tables for archive/restore, never promote them to pins.
INSERT INTO memory_lessons(id,scope,owner,content,attribute,provenance,updated_at)
-- The same snapshot upgraded on two machines must merge back to one row.
-- Do not embed private lesson text in IDs exposed in receipts or traces.
SELECT 'experience:' || bot_id || ':' || created_at || ':' ||
    row_number() OVER (PARTITION BY bot_id,created_at ORDER BY lesson),
    'bot:' || bot_id, bot_id,
    lesson, '', 'legacy:experience', created_at FROM bot_personal_lessons WHERE trim(bot_id)<>'' AND trim(lesson)<>''
UNION ALL
SELECT 'notes:' || bot_id, 'bot:' || bot_id, bot_id, text, 'notes', 'legacy:notes:' || source, created_at
FROM bot_notes n WHERE trim(bot_id)<>'' AND trim(text)<>'' AND version=(SELECT max(version) FROM bot_notes WHERE bot_id=n.bot_id)
UNION ALL
SELECT 'rules:' || bot_id, 'bot:' || bot_id, bot_id, text, 'rules', 'legacy:rules', updated_at
FROM bot_self_rules WHERE trim(bot_id)<>'' AND trim(text)<>'';

CREATE VIEW memory_items AS
SELECT rowid AS source_row,id,version,scope,content,'lesson' AS kind,attribute,updated_at,provenance,owner
FROM memory_lessons WHERE removed_at IS NULL
UNION ALL
SELECT rowid,id,1,CASE WHEN scope_owner='' THEN 'general' ELSE 'bot:' || scope_owner END,
    text,'pin',attribute,updated_at,'operator',scope_owner
FROM pinned_instructions WHERE superseded_by IS NULL AND removed_at IS NULL AND deleted_at IS NULL
UNION ALL
SELECT rowid,id,version,memory_scope,text,'memory',attribute,updated_at,'derived',''
FROM derived_records WHERE kind='memory' AND status='active';

-- File imports may run after SQL migrations. Only fresh imports enter Memory.
CREATE TRIGGER memory_import_note AFTER INSERT ON bot_notes
WHEN new.source='import' AND trim(new.text)<>'' AND trim(new.bot_id)<>'' BEGIN
    INSERT OR IGNORE INTO memory_lessons(id,scope,owner,content,attribute,provenance,updated_at)
    VALUES ('notes:' || new.bot_id, 'bot:' || new.bot_id, new.bot_id, new.text,
            'notes', 'legacy:notes:import', new.created_at);
END;

CREATE TRIGGER retire_private_lessons AFTER DELETE ON bots BEGIN
    UPDATE memory_lessons SET version=version+1, removed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
    WHERE scope='bot:' || old.id AND removed_at IS NULL;
END;

CREATE VIRTUAL TABLE memory_lessons_fts USING fts5(
    content, attribute, content='memory_lessons', content_rowid='rowid',
    tokenize='porter unicode61 remove_diacritics 2'
);
INSERT INTO memory_lessons_fts(memory_lessons_fts) VALUES ('rebuild');
CREATE TRIGGER memory_lessons_fts_insert AFTER INSERT ON memory_lessons BEGIN
    INSERT INTO memory_lessons_fts(rowid,content,attribute) VALUES(new.rowid,new.content,new.attribute);
END;
CREATE TRIGGER memory_lessons_fts_delete AFTER DELETE ON memory_lessons BEGIN
    INSERT INTO memory_lessons_fts(memory_lessons_fts,rowid,content,attribute)
    VALUES('delete',old.rowid,old.content,old.attribute);
END;
CREATE TRIGGER memory_lessons_fts_update AFTER UPDATE OF content,attribute,rowid ON memory_lessons BEGIN
    INSERT INTO memory_lessons_fts(memory_lessons_fts,rowid,content,attribute)
    VALUES('delete',old.rowid,old.content,old.attribute);
    INSERT INTO memory_lessons_fts(rowid,content,attribute) VALUES(new.rowid,new.content,new.attribute);
END;

CREATE VIRTUAL TABLE pinned_instructions_fts USING fts5(
    text, attribute, content='pinned_instructions', content_rowid='rowid',
    tokenize='porter unicode61 remove_diacritics 2'
);
INSERT INTO pinned_instructions_fts(pinned_instructions_fts) VALUES ('rebuild');
CREATE TRIGGER pinned_instructions_fts_insert AFTER INSERT ON pinned_instructions BEGIN
    INSERT INTO pinned_instructions_fts(rowid,text,attribute) VALUES(new.rowid,new.text,new.attribute);
END;
CREATE TRIGGER pinned_instructions_fts_delete AFTER DELETE ON pinned_instructions BEGIN
    INSERT INTO pinned_instructions_fts(pinned_instructions_fts,rowid,text,attribute)
    VALUES('delete',old.rowid,old.text,old.attribute);
END;
CREATE TRIGGER pinned_instructions_fts_update AFTER UPDATE OF text,attribute,rowid ON pinned_instructions BEGIN
    INSERT INTO pinned_instructions_fts(pinned_instructions_fts,rowid,text,attribute)
    VALUES('delete',old.rowid,old.text,old.attribute);
    INSERT INTO pinned_instructions_fts(rowid,text,attribute) VALUES(new.rowid,new.text,new.attribute);
END;
