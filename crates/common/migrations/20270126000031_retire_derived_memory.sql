-- Memory now has one store for notes (`memory_lessons`) beside the user's instructions and chat
-- notes. Move what the retired derived layer still held into it, then drop that layer.
PRAGMA defer_foreign_keys = ON;

-- A note never reaches a bot that the old item could not reach. Items with an unknown scope or
-- recipient were never recalled, so they are not carried over.
CREATE TABLE retired_memory AS
WITH main(id) AS (SELECT COALESCE((SELECT id FROM bots WHERE is_main = 1), 'main')),
scoped AS (
    SELECT r.*,
        CASE
            WHEN r.kind = 'memory' AND (r.memory_scope = 'general' OR r.memory_scope GLOB 'space:?*'
                OR r.memory_scope GLOB 'conversation:?*') THEN r.memory_scope
            WHEN r.kind = 'memory' AND EXISTS (
                SELECT 1 FROM bots WHERE r.memory_scope = 'bot:' || id) THEN r.memory_scope
            WHEN r.kind = 'guidance' AND r.target = 'team' AND r.team_delivery_eligible = 1
                AND r.claim_scope = 'global' AND r.memory_scope = 'general'
                AND json_array_length(r.evidence_json) > 0
                AND NOT EXISTS (
                    SELECT 1 FROM json_each(r.evidence_json) e
                    WHERE e.value NOT IN (SELECT id FROM shareable_observations)
                ) THEN 'general'
            WHEN r.kind = 'guidance' AND r.target = 'main'
                AND r.memory_scope IN ('general', 'bot:' || (SELECT id FROM main))
                THEN 'bot:' || (SELECT id FROM main)
            WHEN r.kind = 'guidance' AND EXISTS (
                SELECT 1 FROM bots b WHERE r.target = 'agent:' || b.id
                    AND r.memory_scope IN ('general', 'bot:' || b.id)
            ) THEN 'bot:' || substr(r.target, 7)
        END AS note_scope
    FROM derived_records r
    WHERE r.status = 'active' AND trim(r.text) <> ''
)
SELECT s.id, s.note_scope AS scope, s.updated_at, 'legacy:' || s.kind AS provenance,
    CASE WHEN s.note_scope GLOB 'bot:*' THEN substr(s.note_scope, 5)
         ELSE (SELECT id FROM main) END AS owner,
    -- A condition or qualifier limits the statement, so it stays with the words.
    s.text
    || CASE WHEN trim(s.conditions) = '' OR instr(lower(s.text), lower(trim(s.conditions))) > 0
            THEN '' ELSE char(10) || 'When: ' || trim(s.conditions) END
    || COALESCE((
        SELECT char(10) || 'Note: ' || group_concat(trim(q.value), '; ')
        FROM json_each(CASE WHEN json_valid(s.qualifiers_json) THEN s.qualifiers_json ELSE '[]' END) q
        WHERE q.type = 'text' AND trim(q.value) <> ''
            AND instr(lower(s.text), lower(trim(q.value))) = 0
    ), '') AS content
FROM scoped s
WHERE s.note_scope IS NOT NULL;

-- The id stays, so history still leads to the note. No attribute: automatic recall reads one as
-- the note's topic, and these were matched on their words.
INSERT OR IGNORE INTO memory_lessons (id, scope, owner, content, attribute, provenance, updated_at)
SELECT r.id, r.scope, r.owner, r.content, '', r.provenance, r.updated_at
FROM retired_memory r
WHERE NOT EXISTS (
    SELECT 1 FROM memory_lessons m
    WHERE m.scope = r.scope AND m.owner = r.owner AND m.removed_at IS NULL
        AND m.model_id IS NULL AND m.tool_name IS NULL AND m.expires_at IS NULL
        AND trim(replace(m.content, char(13, 10), char(10)))
            = trim(replace(r.content, char(13, 10), char(10)))
)
AND NOT EXISTS (
    SELECT 1 FROM retired_memory o
    WHERE o.scope = r.scope AND o.owner = r.owner AND trim(o.content) = trim(r.content)
        AND (o.updated_at, o.id) > (r.updated_at, r.id)
);
DROP TABLE retired_memory;

-- Proposal history rechecked its evidence on every read. The evidence goes, so keep the answer.
UPDATE dream_proposals SET redacted = 1
WHERE redacted = 0 AND (
    json_type(evidence_json) <> 'array' OR json_array_length(evidence_json) = 0
    OR EXISTS (
        SELECT 1 FROM json_each(evidence_json) e
        WHERE e.value NOT IN (SELECT id FROM shareable_observations)
    )
);

DROP VIEW memory_items;
DROP VIEW dream_change_snapshots;
DROP VIEW shareable_observations;
DROP TABLE dream_priority_sources;
DROP TABLE dream_regression_cases;

-- `record_id` stays as plain text for history. A table rebuilt under deferred foreign keys keeps
-- its children valid once every row is back.
DROP TRIGGER dream_archive_change;
DROP TRIGGER dream_archive_change_status;
CREATE TABLE dream_changes_kept AS SELECT * FROM dream_changes ORDER BY rowid;
DROP TABLE dream_changes;
CREATE TABLE dream_changes (
    id TEXT PRIMARY KEY,
    dream_id TEXT NOT NULL REFERENCES dream_runs(id),
    operation TEXT NOT NULL CHECK (operation IN ('add', 'merge', 'split', 'rephrase', 'retire', 'return', 'delete', 'flag_conflict', 'reclassify', 'attach', 'near_collision', 'mark_outdated', 'repair_link', 'move', 'pin_rephrase', 'pin_retire', 'pin_delete')),
    record_id TEXT,
    inputs_json TEXT NOT NULL DEFAULT '[]',
    base_version INTEGER,
    text TEXT,
    detail_json TEXT NOT NULL DEFAULT '{}',
    evidence_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'applied', 'approved', 'rejected', 'dropped', 'logged')),
    reason TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT,
    gate TEXT CHECK (gate IN ('auto', 'approval')),
    gate_reason TEXT,
    undone_at TEXT,
    decided_by TEXT CHECK (decided_by IN ('operator', 'expiry')),
    pin_id TEXT REFERENCES pinned_instructions(id)
);
INSERT INTO dream_changes (id, dream_id, operation, record_id, inputs_json, base_version, text,
    detail_json, evidence_json, status, reason, created_at, decided_at, gate, gate_reason,
    undone_at, decided_by, pin_id)
SELECT id, dream_id, operation, record_id, inputs_json, base_version, text,
    detail_json, evidence_json, status, reason, created_at, decided_at, gate, gate_reason,
    undone_at, decided_by, pin_id
FROM dream_changes_kept ORDER BY rowid;
DROP TABLE dream_changes_kept;
CREATE INDEX idx_dream_changes_created ON dream_changes(created_at);
CREATE INDEX idx_dream_changes_record ON dream_changes(record_id);
CREATE INDEX idx_dream_changes_status_gate ON dream_changes(status, gate, gate_reason);

CREATE TRIGGER dream_archive_change AFTER INSERT ON dream_changes
WHEN NOT EXISTS(SELECT 1 FROM dream_proposals WHERE id=NEW.id)
BEGIN
    INSERT INTO dream_proposals(id,dream_id,kind,subject,after_text,evidence_json,created_at,redacted)
        VALUES(NEW.id,NEW.dream_id,
          CASE WHEN NEW.operation LIKE 'pin_%' THEN 'pin'
               ELSE coalesce(json_extract(NEW.detail_json,'$.kind'),'memory') END,
          coalesce(json_extract(NEW.detail_json,'$.subject'),NEW.operation),
          CASE WHEN NEW.operation LIKE 'pin_%' OR NEW.operation IN ('delete','retire') THEN NULL
               ELSE NEW.text END,
          NEW.evidence_json,NEW.created_at,1);
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
        VALUES(NEW.id,NEW.dream_id,NEW.status,NEW.reason,NEW.created_at,
          json_object('operation',NEW.operation,'baseVersion',NEW.base_version,
                      'recordId',NEW.record_id,'inputs',json(NEW.inputs_json),
                      'detail',CASE WHEN NEW.pin_id IS NULL THEN json(NEW.detail_json) END));
END;
CREATE TRIGGER dream_archive_change_status AFTER UPDATE ON dream_changes
WHEN OLD.status<>NEW.status OR OLD.undone_at IS NOT NEW.undone_at
    OR OLD.gate_reason IS NOT NEW.gate_reason OR OLD.text IS NOT NEW.text
BEGIN
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
    VALUES(NEW.id,NEW.dream_id,
        CASE WHEN NEW.undone_at IS NOT NULL THEN 'rolled_back' ELSE NEW.status END,
        coalesce(NEW.reason,NEW.gate_reason),coalesce(NEW.undone_at,NEW.decided_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        json_object('gate',NEW.gate,'gateReason',NEW.gate_reason,
            'revision',CASE WHEN NEW.pin_id IS NULL AND OLD.text IS NOT NEW.text THEN NEW.text END));
END;

DROP TABLE derived_record_versions;
DROP TABLE derived_records_fts;
DROP TABLE derived_records;
DROP TRIGGER observations_no_delete;
DROP TRIGGER observations_no_update;
DROP TABLE observations;
DELETE FROM dream_exposures WHERE kind = 'guidance';
ALTER TABLE dream_runs DROP COLUMN observations;
ALTER TABLE dream_checkpoints DROP COLUMN observation_sequence;

CREATE VIEW memory_items AS
SELECT rowid AS source_row,id,version,scope,content,'lesson' AS kind,attribute,updated_at,provenance,owner,
       model_id,tool_name,expires_at,0 AS always_apply
FROM memory_lessons WHERE removed_at IS NULL AND (expires_at IS NULL OR julianday(expires_at)>julianday('now'))
UNION ALL
SELECT rowid,id,1,CASE WHEN scope_owner='' THEN 'general' ELSE 'bot:' || scope_owner END,
    text,'pin',attribute,updated_at,'operator',scope_owner,NULL,NULL,NULL,always_apply
FROM pinned_instructions WHERE superseded_by IS NULL AND removed_at IS NULL AND deleted_at IS NULL;

-- The context map no longer carries this layer: drop its nodes, their edges, and the anchors
-- that only they held.
CREATE TABLE retired_neighbors AS
SELECT DISTINCT n.id FROM kg_nodes n JOIN kg_edges e ON n.id IN (e.src, e.dst)
JOIN kg_nodes m ON m.id IN (e.src, e.dst) AND m.kind IN ('mem', 'obs')
WHERE n.kind NOT IN ('mem', 'obs');
DELETE FROM kg_nodes WHERE kind IN ('mem', 'obs');
DELETE FROM kg_nodes WHERE kind = 'anchor' AND id IN (SELECT id FROM retired_neighbors)
    AND NOT EXISTS (SELECT 1 FROM kg_edges WHERE src = kg_nodes.id OR dst = kg_nodes.id);
UPDATE kg_nodes SET degree = (
    SELECT COUNT(*) FROM kg_edges WHERE active = 1 AND (src = kg_nodes.id OR dst = kg_nodes.id)
) WHERE id IN (SELECT id FROM retired_neighbors);
DROP TABLE retired_neighbors;
