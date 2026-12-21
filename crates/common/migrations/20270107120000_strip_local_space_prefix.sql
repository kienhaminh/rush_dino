-- Strip legacy `@local/` virtual mount prefix from My Space paths and replace
-- the hybrid view check with `space_local_entries`.
DELETE FROM space_local_entries
WHERE path NOT LIKE '@local/%'
  AND EXISTS (
    SELECT 1 FROM space_local_entries l
    WHERE l.space_id = space_local_entries.space_id
      AND l.path = '@local/' || space_local_entries.path
  );
UPDATE space_local_entries SET path = substr(path, 8) WHERE path LIKE '@local/%';

DELETE FROM space_files
WHERE path NOT LIKE '@local/%'
  AND EXISTS (
    SELECT 1 FROM space_files l
    WHERE l.space_id = space_files.space_id
      AND l.path = '@local/' || space_files.path
  );
UPDATE space_files SET path = substr(path, 8) WHERE path LIKE '@local/%';

DELETE FROM space_edits
WHERE path NOT LIKE '@local/%'
  AND EXISTS (
    SELECT 1 FROM space_edits l
    WHERE l.space_id = space_edits.space_id
      AND l.path = '@local/' || space_edits.path
  );
UPDATE space_edits SET path = substr(path, 8) WHERE path LIKE '@local/%';

UPDATE space_local_jobs SET path = substr(path, 8) WHERE path LIKE '@local/%';
UPDATE space_local_jobs SET result = substr(result, 8) WHERE result LIKE '@local/%';

UPDATE spaces
SET path = ''
WHERE id = '00000000-0000-4000-8000-000000000001'
  AND path = '@local'
  AND NOT EXISTS (SELECT 1 FROM spaces WHERE path = '');

DROP VIEW IF EXISTS dream_eligible_internal_knowledge;
CREATE VIEW dream_eligible_internal_knowledge AS
SELECT p.id AS promotion_id, p.dream_id, p.space_id, p.record_id, p.base_version,
       p.text, p.evidence_json
FROM context_promotions p
JOIN spaces s ON s.id=p.space_id AND s.managed=1
JOIN derived_records r ON r.id=p.record_id AND r.kind='memory' AND r.status='active'
    AND r.version=p.base_version AND r.memory_scope='project:' || p.space_id
    AND r.text=p.text AND r.evidence_json=p.evidence_json
WHERE p.status='pending' AND json_valid(p.evidence_json)
  AND json_type(p.evidence_json)='array' AND json_array_length(p.evidence_json)>=2
  AND NOT EXISTS (
    SELECT 1 FROM json_each(p.evidence_json) e
    WHERE e.type <> 'text' OR NOT EXISTS (
      SELECT 1 FROM shareable_observations o
      JOIN conversations c ON c.id=json_extract(o.evidence_json,'$.conversationId')
          AND c.owner_id='local' AND c.kind='user'
      JOIN messages m ON m.id=json_extract(o.evidence_json,'$.userMessageId')
          AND m.conversation_id=c.id AND m.role='user'
      WHERE o.id=e.value AND o.provenance='user'
        AND EXISTS (SELECT 1 FROM space_files f WHERE f.conversation_id=c.id
          AND f.space_id=p.space_id
          AND NOT EXISTS (SELECT 1 FROM space_local_entries le WHERE le.space_id=f.space_id AND lower(le.path)=lower(f.path)))
        AND NOT EXISTS (SELECT 1 FROM space_files f WHERE f.conversation_id=c.id
          AND (f.space_id<>p.space_id
            OR EXISTS (SELECT 1 FROM space_local_entries le WHERE le.space_id=f.space_id AND lower(le.path)=lower(f.path))))
    )
  )
  AND (SELECT COUNT(DISTINCT json_extract(o.evidence_json,'$.conversationId'))
       FROM json_each(p.evidence_json) e JOIN observations o ON o.id=e.value)>=2;
