-- Persist server-derived run policy on queued messages; legacy messages use standard policy.
ALTER TABLE agent_messages ADD COLUMN permission_policy TEXT NOT NULL DEFAULT 'standard'
    CHECK (permission_policy IN ('standard', 'full_access'));
