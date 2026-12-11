-- Revisit only drafts whose source wording was already approved for disclosure.
-- The saved snapshot prevents a later edit from being treated as the old draft.
INSERT OR IGNORE INTO dream_judge_retries(stage, item_key, payload, last_dream)
SELECT 'team_recheck', r.id,
       json_object('version', r.version, 'text', r.text, 'evidence', json(r.evidence_json)), ''
FROM derived_records r
WHERE r.kind='guidance' AND r.target='team' AND r.status='waiting'
  AND r.claim_scope='global' AND r.memory_scope='general'
  AND json_array_length(r.evidence_json)>0
  AND EXISTS (SELECT 1 FROM dream_changes c WHERE c.record_id=r.id
              AND c.operation='add' AND c.status='waiting'
              AND json_extract(c.detail_json,'$.teamCandidate')=1)
  AND NOT EXISTS (
    SELECT 1 FROM json_each(r.evidence_json) e
    WHERE NOT EXISTS (
      SELECT 1 FROM dream_team_nominations n
      JOIN shareable_observations s ON s.id=n.observation_id
      WHERE s.id=e.value AND n.wording=r.text
    )
  );
