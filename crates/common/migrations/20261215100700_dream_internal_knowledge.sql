-- An index reference, not a copy: visibility is re-evaluated from current source data.
CREATE TABLE dream_internal_knowledge (
    promotion_id TEXT PRIMARY KEY REFERENCES context_promotions(id) ON DELETE CASCADE,
    indexed_at TEXT NOT NULL
);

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
          AND f.space_id=p.space_id AND lower(f.path) NOT LIKE '@local/%' AND lower(f.path)<>'@local')
        AND NOT EXISTS (SELECT 1 FROM space_files f WHERE f.conversation_id=c.id
          AND (f.space_id<>p.space_id OR lower(f.path) LIKE '@local/%' OR lower(f.path)='@local'))
    )
  )
  AND (SELECT COUNT(DISTINCT json_extract(o.evidence_json,'$.conversationId'))
       FROM json_each(p.evidence_json) e JOIN observations o ON o.id=e.value)>=2;
