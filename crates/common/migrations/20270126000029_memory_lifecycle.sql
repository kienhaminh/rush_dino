-- Existing instructions have no reliable proof of applicability to every topic.
ALTER TABLE pinned_instructions ADD COLUMN always_apply INTEGER NOT NULL DEFAULT 0 CHECK (always_apply IN (0,1));
ALTER TABLE memory_lessons ADD COLUMN model_id TEXT;
ALTER TABLE memory_lessons ADD COLUMN tool_name TEXT;
ALTER TABLE memory_lessons ADD COLUMN expires_at TEXT;
ALTER TABLE memory_lesson_versions ADD COLUMN model_id TEXT;
ALTER TABLE memory_lesson_versions ADD COLUMN tool_name TEXT;
ALTER TABLE memory_lesson_versions ADD COLUMN expires_at TEXT;

DROP TRIGGER memory_lesson_revision;
CREATE TRIGGER memory_lesson_revision BEFORE UPDATE ON memory_lessons BEGIN
    SELECT CASE WHEN NEW.owner<>OLD.owner OR NEW.scope<>OLD.scope OR NEW.id<>OLD.id OR NEW.version<>OLD.version+1
        THEN RAISE(ABORT,'invalid memory revision') END;
    INSERT INTO memory_lesson_versions
        (id,version,content,attribute,provenance,updated_at,removed_at,model_id,tool_name,expires_at)
    VALUES (OLD.id,OLD.version,OLD.content,OLD.attribute,OLD.provenance,OLD.updated_at,OLD.removed_at,
            OLD.model_id,OLD.tool_name,OLD.expires_at);
END;

CREATE INDEX memory_lesson_equivalent ON memory_lessons(
    scope,owner,attribute,model_id,tool_name,expires_at,trim(replace(content,char(13,10),char(10))),updated_at DESC,id
) WHERE removed_at IS NULL;
CREATE INDEX memory_lesson_expiry ON memory_lessons(expires_at)
    WHERE removed_at IS NULL AND expires_at IS NOT NULL;

DROP VIEW memory_items;
CREATE VIEW memory_items AS
SELECT rowid AS source_row,id,version,scope,content,'lesson' AS kind,attribute,updated_at,provenance,owner,
       model_id,tool_name,expires_at,0 AS always_apply
FROM memory_lessons WHERE removed_at IS NULL AND (expires_at IS NULL OR julianday(expires_at)>julianday('now'))
UNION ALL
SELECT rowid,id,1,CASE WHEN scope_owner='' THEN 'general' ELSE 'bot:' || scope_owner END,
    text,'pin',attribute,updated_at,'operator',scope_owner,NULL,NULL,NULL,always_apply
FROM pinned_instructions WHERE superseded_by IS NULL AND removed_at IS NULL AND deleted_at IS NULL
UNION ALL
SELECT rowid,id,version,memory_scope,text,'memory',attribute,updated_at,'derived','',NULL,NULL,NULL,0
FROM derived_records WHERE kind='memory' AND status='active';
