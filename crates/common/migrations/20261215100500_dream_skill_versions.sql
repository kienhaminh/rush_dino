-- The journal is committed before touching the installed file. Both images are retained
-- so an interrupted activation or rollback can be completed safely on restart.
CREATE TABLE dream_skill_versions (
    proposal_id TEXT PRIMARY KEY REFERENCES dream_skill_proposals(id),
    skill TEXT NOT NULL,
    before_content BLOB NOT NULL,
    after_content BLOB NOT NULL,
    before_hash TEXT NOT NULL,
    after_hash TEXT NOT NULL,
    automatic INTEGER NOT NULL DEFAULT 0 CHECK(automatic IN (0, 1)),
    state TEXT NOT NULL CHECK(state IN ('activating', 'active', 'rolling_back', 'rolled_back')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX dream_skill_versions_pending ON dream_skill_versions(skill)
    WHERE state IN ('activating', 'rolling_back');
