-- One memory for the whole team: notes and instructions no longer belong to a bot, a Space or a
-- chat. Channel notes stay in their own table, because outsiders take part in those chats.
PRAGMA defer_foreign_keys = ON;

DROP VIEW memory_items;
DROP TRIGGER memory_lesson_revision;
DROP TRIGGER memory_import_note;
DROP TRIGGER retire_private_lessons;
DROP TRIGGER private_instruction_source_insert;
DROP TRIGGER private_instruction_source_update;
DROP INDEX memory_lessons_live;
DROP INDEX memory_lesson_equivalent;
DROP INDEX idx_personal_pin_source;
DROP INDEX idx_pinned_instructions_active_key;

-- What was limited to one place now says so in its own words. What belonged to Main, or to the
-- user's direct chat with a bot, was meant generally and keeps its words.
CREATE TABLE shared_notes AS
SELECT l.id, l.scope,
    CASE
        WHEN l.scope GLOB 'bot:*' THEN CASE
            WHEN b.is_main = 0 AND l.attribute IN ('notes', 'rules')
                THEN 'For ' || COALESCE(NULLIF(trim(b.display_name), ''), b.slug) || ': ' ELSE '' END
        WHEN l.scope GLOB 'space:*' THEN 'In ' || s.name || ': '
        WHEN l.scope GLOB 'conversation:group:*' THEN 'In the group ' || g.title || ': '
        WHEN c.id = 'desktop' OR c.id GLOB 'desktop-peer:*' THEN ''
        WHEN trim(COALESCE(c.title, '')) = '' THEN 'In one chat: '
        ELSE 'In the chat “' || trim(c.title) || '”: '
    END AS place,
    (b.id IS NULL AND s.id IS NULL AND g.id IS NULL AND c.id IS NULL) AS orphan
FROM memory_lessons l
LEFT JOIN bots b ON l.scope = 'bot:' || b.id
LEFT JOIN spaces s ON l.scope = 'space:' || s.id
LEFT JOIN group_chats g ON l.scope = 'conversation:group:' || g.id
LEFT JOIN conversations c ON l.scope = 'conversation:' || c.id
WHERE l.scope <> 'general';
CREATE UNIQUE INDEX shared_notes_id ON shared_notes(id);

UPDATE memory_lessons SET content = (SELECT place FROM shared_notes n WHERE n.id = memory_lessons.id) || content
WHERE id IN (SELECT id FROM shared_notes WHERE place <> '' AND NOT orphan);
-- An undo brings an earlier text back, so it carries the same words.
UPDATE memory_lesson_versions SET content = (SELECT place FROM shared_notes n WHERE n.id = memory_lesson_versions.id) || content
WHERE id IN (SELECT id FROM shared_notes WHERE place <> '' AND NOT orphan);
-- Nobody could recall a note whose bot, Space or chat is gone.
UPDATE memory_lessons SET removed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE removed_at IS NULL AND id IN (SELECT id FROM shared_notes WHERE orphan);

-- An instruction given to one bot names it, unless that bot was Main. Its topic names it too, so
-- it neither replaces nor is replaced by the shared instruction on that topic.
CREATE TABLE shared_pins AS
SELECT p.id, p.attribute AS old_attribute,
    b.id IS NULL AS orphan,
    CASE WHEN b.is_main = 0 THEN 'For ' || COALESCE(NULLIF(trim(b.display_name), ''), b.slug) || ': ' ELSE '' END AS place,
    CASE WHEN b.id IS NULL OR (b.is_main = 1 AND NOT EXISTS (
            SELECT 1 FROM pinned_instructions t WHERE t.scope_owner = '' AND t.subject = p.subject
                AND t.attribute = p.attribute AND t.superseded_by IS NULL AND t.removed_at IS NULL))
        THEN p.attribute
        ELSE lower(b.slug) || ' ' || p.attribute END AS attribute,
    (SELECT t.id FROM pinned_instructions t WHERE b.is_main = 1 AND t.scope_owner = ''
        AND t.superseded_by IS NULL AND t.removed_at IS NULL AND trim(t.text) = trim(p.text) LIMIT 1) AS same
FROM pinned_instructions p LEFT JOIN bots b ON b.id = p.scope_owner
WHERE p.scope_owner <> '';
CREATE UNIQUE INDEX shared_pins_id ON shared_pins(id);
UPDATE shared_pins SET attribute = attribute || ' ' || substr(id, 1, 8)
WHERE attribute <> old_attribute AND EXISTS (
    SELECT 1 FROM pinned_instructions t WHERE t.scope_owner = '' AND t.attribute = shared_pins.attribute);
INSERT OR IGNORE INTO claim_attributes (name, description, created_at)
SELECT n.attribute, p.text, p.created_at FROM shared_pins n JOIN pinned_instructions p USING (id);
UPDATE pinned_instructions SET
    attribute = (SELECT attribute FROM shared_pins n WHERE n.id = pinned_instructions.id),
    text = CASE WHEN superseded_by IS NULL AND removed_at IS NULL
        THEN (SELECT place FROM shared_pins n WHERE n.id = pinned_instructions.id) || text ELSE text END,
    superseded_by = COALESCE(superseded_by, (
        SELECT same FROM shared_pins n WHERE n.id = pinned_instructions.id
            AND pinned_instructions.removed_at IS NULL)),
    removed_at = CASE WHEN superseded_by IS NULL AND removed_at IS NULL
            AND (SELECT orphan FROM shared_pins n WHERE n.id = pinned_instructions.id)
        THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now') ELSE removed_at END
WHERE id IN (SELECT id FROM shared_pins);

-- The user's own words in a group were kept among the notes; they join the instructions.
CREATE TABLE group_words AS
SELECT id, content, updated_at, removed_at, owner,
    CASE WHEN trim(attribute) = '' THEN 'instruction ' || id
        ELSE lower(trim(attribute)) || ' ' || substr(id, 1, 8) END AS attribute,
    substr(provenance, 16) AS message_id
FROM memory_lessons WHERE provenance GLOB 'operator:group:*' AND removed_at IS NULL;
INSERT OR IGNORE INTO claim_attributes (name, description, created_at)
SELECT attribute, content, updated_at FROM group_words;
INSERT INTO pinned_instructions (id, text, subject, attribute, created_at, updated_at, instructed_at,
    original_text, operator_message_id, source_bot_id, always_apply)
SELECT id, content, 'user', attribute, updated_at, updated_at, updated_at, content, message_id, owner, 0
FROM group_words;
DELETE FROM memory_lessons WHERE provenance GLOB 'operator:group:*';

DROP TABLE shared_notes;
DROP TABLE shared_pins;
DROP TABLE group_words;

ALTER TABLE memory_lessons DROP COLUMN scope;
ALTER TABLE pinned_instructions DROP COLUMN scope_owner;

CREATE INDEX memory_lessons_live ON memory_lessons(updated_at DESC) WHERE removed_at IS NULL;
CREATE INDEX memory_lesson_equivalent ON memory_lessons(
    attribute,model_id,tool_name,expires_at,trim(replace(content,char(13,10),char(10))),updated_at DESC,id
) WHERE removed_at IS NULL;
CREATE UNIQUE INDEX idx_pinned_instructions_active_key ON pinned_instructions(subject, attribute)
    WHERE superseded_by IS NULL AND removed_at IS NULL;

CREATE TRIGGER memory_lesson_revision BEFORE UPDATE ON memory_lessons BEGIN
    SELECT CASE WHEN NEW.owner<>OLD.owner OR NEW.id<>OLD.id OR NEW.version<>OLD.version+1
        THEN RAISE(ABORT,'invalid memory revision') END;
    INSERT INTO memory_lesson_versions
        (id,version,content,attribute,provenance,updated_at,removed_at,model_id,tool_name,expires_at)
    VALUES (OLD.id,OLD.version,OLD.content,OLD.attribute,OLD.provenance,OLD.updated_at,OLD.removed_at,
            OLD.model_id,OLD.tool_name,OLD.expires_at);
END;

-- File imports may run after SQL migrations. An old notes file was written for one bot.
CREATE TRIGGER memory_import_note AFTER INSERT ON bot_notes
WHEN new.source='import' AND trim(new.text)<>'' AND trim(new.bot_id)<>'' BEGIN
    INSERT OR IGNORE INTO memory_lessons(id,owner,content,attribute,provenance,updated_at)
    VALUES ('notes:' || new.bot_id, new.bot_id, COALESCE((
            SELECT 'For ' || COALESCE(NULLIF(trim(display_name), ''), slug) || ': ' FROM bots
            WHERE id = new.bot_id AND is_main = 0), '') || new.text,
        'notes', 'legacy:notes:import', new.created_at);
END;

CREATE VIEW memory_items AS
SELECT rowid AS source_row,id,version,content,'lesson' AS kind,attribute,updated_at,provenance,owner,
       model_id,tool_name,expires_at,0 AS always_apply
FROM memory_lessons WHERE removed_at IS NULL AND (expires_at IS NULL OR julianday(expires_at)>julianday('now'))
UNION ALL
SELECT rowid,id,1,text,'pin',attribute,updated_at,'operator',COALESCE(source_bot_id,''),NULL,NULL,NULL,always_apply
FROM pinned_instructions WHERE superseded_by IS NULL AND removed_at IS NULL AND deleted_at IS NULL;
