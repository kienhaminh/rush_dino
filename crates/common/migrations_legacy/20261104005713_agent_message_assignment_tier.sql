-- Persist an optional per-assignment model tier; legacy and ordinary messages remain unrouted.
ALTER TABLE agent_messages ADD COLUMN assignment_tier TEXT
    CHECK (assignment_tier IS NULL OR assignment_tier IN ('fast', 'balanced', 'deep'));
ALTER TABLE agent_messages ADD COLUMN assignment_profile_id TEXT
    CHECK (assignment_profile_id IS NULL OR length(assignment_profile_id) > 0);
ALTER TABLE agent_messages ADD COLUMN assignment_model TEXT
    CHECK (assignment_model IS NULL OR length(assignment_model) > 0);
