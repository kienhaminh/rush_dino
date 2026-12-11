-- Keep each owner's approved shareable wording separate from the underlying observation.
CREATE TABLE dream_team_nominations (
    observation_id TEXT NOT NULL REFERENCES observations(id) ON DELETE CASCADE,
    owner TEXT,
    wording TEXT NOT NULL CHECK (length(trim(wording)) > 0),
    PRIMARY KEY (observation_id, wording)
);

-- Previously admitted team rules already contained wording cleared for distribution.
-- Preserve that wording for future reviews without exporting the source conversation.
INSERT OR IGNORE INTO dream_team_nominations (observation_id, wording)
SELECT s.id, r.text
FROM derived_records r, json_each(r.evidence_json) e
JOIN shareable_observations s ON s.id=e.value
WHERE r.kind='guidance' AND r.target='team' AND r.team_delivery_eligible=1
  AND r.claim_scope='global' AND r.memory_scope='general' AND length(trim(r.text))>0;
