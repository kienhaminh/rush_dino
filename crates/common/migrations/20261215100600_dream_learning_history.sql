-- Proposal snapshots and their decisions survive trace retention. IDs match the source
-- change, promotion or skill proposal. Only internally generated drafts enter automatic review.
CREATE TABLE dream_proposals (
    id TEXT PRIMARY KEY, dream_id TEXT NOT NULL, kind TEXT NOT NULL, subject TEXT NOT NULL,
    before_text TEXT, after_text TEXT, diff TEXT,
    evidence_json TEXT NOT NULL CHECK(json_valid(evidence_json)),
    created_at TEXT NOT NULL, redacted INTEGER NOT NULL DEFAULT 0,
    automatic INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX dream_proposals_date ON dream_proposals(created_at DESC,id DESC);
CREATE TABLE dream_proposal_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    proposal_id TEXT NOT NULL REFERENCES dream_proposals(id),
    dream_id TEXT, status TEXT NOT NULL, reason TEXT, created_at TEXT NOT NULL,
    data_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(data_json))
);
CREATE INDEX dream_proposal_timeline ON dream_proposal_events(proposal_id,id DESC);
-- Calls may arrive before the proposal transaction or after a provider error.
CREATE TABLE dream_proposal_usage (
    span_id TEXT PRIMARY KEY, proposal_id TEXT NOT NULL, stage TEXT, model TEXT,
    tokens INTEGER, cost_micro_usd INTEGER, trace_id TEXT NOT NULL,
    cache_read_tokens INTEGER, cache_write_tokens INTEGER
);
CREATE INDEX dream_proposal_calls ON dream_proposal_usage(proposal_id);
CREATE TRIGGER dream_archive_call AFTER INSERT ON trace_spans
WHEN NEW.kind='llm_call' AND json_valid(NEW.attributes_json)
    AND json_type(NEW.attributes_json,'$.dreamProposal')='text'
BEGIN
    INSERT OR IGNORE INTO dream_proposal_usage
    SELECT NEW.span_id,json_extract(NEW.attributes_json,'$.dreamProposal'),
        json_extract(NEW.attributes_json,'$.dreamStage'),NEW.model,
        NEW.prompt_tokens+NEW.completion_tokens,NEW.cost_micro_usd,NEW.trace_id,
        NEW.cache_read_tokens,NEW.cache_write_tokens;
END;

-- Historical snapshots use only recorded revisions. Never fill in a missing base
-- with the content currently installed on the machine.
CREATE VIEW dream_change_snapshots AS
SELECT c.id,c.dream_id,
    CASE WHEN c.operation LIKE 'pin_%' THEN 'pin'
         ELSE coalesce(r.kind,json_extract(c.detail_json,'$.kind'),'memory') END AS kind,
    coalesce(r.subject,json_extract(c.detail_json,'$.subject'),c.operation) AS subject,
    CASE WHEN c.operation LIKE 'pin_%' THEN NULL
         WHEN c.operation IN ('merge','split') THEN (
             SELECT group_concat(coalesce(original.text,
                    CASE WHEN current.version=i.value THEN current.text END),char(10)||char(10))
             FROM json_each(c.detail_json,'$.inputVersions') i
             JOIN derived_records current ON current.id=i.key
             LEFT JOIN derived_record_versions original
                 ON original.record_id=i.key AND original.version=i.value)
         WHEN c.operation='delete' THEN coalesce(v.text,c.text)
         ELSE coalesce(v.text,CASE WHEN r.version=c.base_version AND c.base_version>0 THEN r.text END)
         END AS before_text,
    CASE WHEN c.operation LIKE 'pin_%' OR c.operation IN ('delete','retire') THEN NULL
         WHEN c.operation='split' THEN (
             SELECT group_concat(coalesce(original.text,
                    CASE WHEN part.version=0 THEN part.text END),char(10)||char(10))
             FROM json_each(c.detail_json,'$.parts') i JOIN derived_records part ON part.id=i.value
             LEFT JOIN derived_record_versions original
                 ON original.record_id=part.id AND original.version=1 AND original.change_id=c.id)
         ELSE c.text END AS after_text,
    (SELECT json_group_array(DISTINCT e.value) FROM (
        SELECT value FROM json_each(c.evidence_json)
        UNION ALL SELECT value FROM json_each(v.evidence_json)
        UNION ALL SELECT value FROM json_each(r.evidence_json) WHERE r.version=c.base_version
        UNION ALL SELECT source.value FROM json_each(c.detail_json,'$.inputVersions') i
            JOIN derived_record_versions input ON input.record_id=i.key AND input.version=i.value
            JOIN json_each(input.evidence_json) source
    ) e) AS evidence_json,c.created_at,c.operation LIKE 'pin_%' AS redacted
FROM dream_changes c LEFT JOIN derived_records r ON r.id=c.record_id
LEFT JOIN derived_record_versions v ON v.record_id=c.record_id AND v.version=c.base_version;

INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,evidence_json,created_at,redacted)
SELECT * FROM dream_change_snapshots;
INSERT INTO dream_proposals(id,dream_id,kind,subject,after_text,diff,evidence_json,created_at)
SELECT id,dream_id,'skill',skill,candidate,diff,evidence_json,created_at FROM dream_skill_proposals;
INSERT INTO dream_proposals(id,dream_id,kind,subject,after_text,evidence_json,created_at)
SELECT id,dream_id,'knowledge',space_id,text,evidence_json,created_at FROM context_promotions;
INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at)
SELECT id,dream_id,CASE WHEN undone_at IS NOT NULL THEN 'rolled_back' ELSE status END,
       reason,coalesce(undone_at,decided_at,created_at) FROM dream_changes
UNION ALL SELECT id,dream_id,status,rationale,coalesce(applied_at,decided_at,created_at) FROM dream_skill_proposals
UNION ALL SELECT id,dream_id,status,reason,updated_at FROM context_promotions;

CREATE TRIGGER dream_archive_change AFTER INSERT ON dream_changes
WHEN NOT EXISTS(SELECT 1 FROM dream_proposals WHERE id=NEW.id)
BEGIN
    INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,evidence_json,created_at,redacted)
        SELECT * FROM dream_change_snapshots WHERE id=NEW.id;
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
CREATE TRIGGER dream_archive_promotion AFTER INSERT ON context_promotions
WHEN NOT EXISTS(SELECT 1 FROM dream_proposals WHERE id=NEW.id)
BEGIN
    INSERT INTO dream_proposals(id,dream_id,kind,subject,after_text,evidence_json,created_at)
    VALUES(NEW.id,NEW.dream_id,'knowledge',NEW.space_id,NEW.text,NEW.evidence_json,NEW.created_at);
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
    VALUES(NEW.id,NEW.dream_id,NEW.status,NEW.reason,NEW.created_at,
           json_object('recordId',NEW.record_id,'baseVersion',NEW.base_version));
END;
CREATE TRIGGER dream_archive_promotion_status AFTER UPDATE OF status ON context_promotions
WHEN OLD.status<>NEW.status
BEGIN
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
    VALUES(NEW.id,NEW.dream_id,NEW.status,NEW.reason,NEW.updated_at,
           json_object('pageId',NEW.page_id,'revisionId',NEW.revision_id));
END;
CREATE TRIGGER dream_archive_external_skill AFTER INSERT ON dream_skill_proposals
WHEN NOT EXISTS(SELECT 1 FROM dream_proposals WHERE id=NEW.id)
BEGIN
    INSERT INTO dream_proposals(id,dream_id,kind,subject,after_text,diff,evidence_json,created_at)
    VALUES(NEW.id,NEW.dream_id,'skill',NEW.skill,NEW.candidate,NEW.diff,NEW.evidence_json,NEW.created_at);
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
    VALUES(NEW.id,NEW.dream_id,NEW.status,NEW.rationale,NEW.created_at,json_object('baseHash',NEW.base_hash));
END;
CREATE TRIGGER dream_archive_skill_status AFTER UPDATE OF status ON dream_skill_proposals
WHEN OLD.status<>NEW.status
BEGIN
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,created_at,data_json)
    VALUES(NEW.id,NEW.dream_id,NEW.status,coalesce(NEW.applied_at,NEW.decided_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        json_object('automatic',(SELECT automatic FROM dream_skill_versions WHERE proposal_id=NEW.id)));
END;
CREATE TRIGGER dream_archive_rollback AFTER UPDATE OF state ON dream_skill_versions
WHEN NEW.state='rolled_back' AND OLD.state<>NEW.state
BEGIN
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,created_at,data_json)
    SELECT NEW.proposal_id,dream_id,'rolled_back',NEW.updated_at,
        json_object('restoredHash',NEW.before_hash,'removedHash',NEW.after_hash)
    FROM dream_proposals WHERE id=NEW.proposal_id;
END;

-- No cross-bot raw evidence enters the shared validator. A task contributes only
-- if a single version of the named skill was actually present on its traces.
CREATE VIEW dream_skill_support AS
SELECT DISTINCT p.id AS proposal_id,o.id AS observation_id,t.task_id
FROM dream_skill_proposals p JOIN dream_proposals a ON a.id=p.id AND a.automatic=1
JOIN json_each(p.evidence_json) j
JOIN shareable_observations o ON o.id=j.value AND o.provenance IN ('user','system')
JOIN dream_tasks t ON t.agent_id='main' AND t.status IN ('completed','failed')
    AND o.id IN (SELECT value FROM json_each(t.observation_ids))
WHERE EXISTS(SELECT 1 FROM json_each(t.trace_ids) l JOIN dream_exposures x
   ON x.trace_id=l.value AND x.agent_id=t.agent_id AND x.kind='skill' AND x.subject=p.skill
   WHERE x.version=p.base_hash)
AND NOT EXISTS(SELECT 1 FROM json_each(t.trace_ids) l JOIN dream_exposures x
   ON x.trace_id=l.value AND x.agent_id=t.agent_id AND x.kind='skill' AND x.subject=p.skill
   WHERE x.version<>p.base_hash);

CREATE VIEW dream_skill_review_queue AS
SELECT p.id,p.skill,p.base_hash,p.candidate,p.diff,a.before_text,p.evidence_json,
       e.status,e.data_json,e.created_at
FROM dream_skill_proposals p JOIN dream_proposals a ON a.id=p.id
JOIN dream_proposal_events e ON e.id=(SELECT max(id) FROM dream_proposal_events WHERE proposal_id=p.id)
WHERE p.status='proposed' AND a.automatic=1 AND a.redacted=0 AND a.kind='skill'
    AND a.subject=p.skill AND a.after_text=p.candidate AND a.evidence_json=p.evidence_json
    AND a.before_text IS NOT NULL AND p.diff=a.diff
    AND (e.status IN ('proposed','verified') OR
         (e.status='inconclusive' AND julianday(e.created_at)<julianday('now','-1 day')
          AND (SELECT count(*) FROM dream_proposal_events f WHERE f.proposal_id=p.id AND f.status='inconclusive')<3));
