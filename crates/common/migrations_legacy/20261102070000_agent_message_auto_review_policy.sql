-- Allow Auto Review snapshots while retaining existing queued-message policies.
CREATE TEMP TABLE saved_message_policies AS SELECT id, permission_policy FROM agent_messages;
ALTER TABLE agent_messages DROP COLUMN permission_policy;
ALTER TABLE agent_messages ADD COLUMN permission_policy TEXT NOT NULL DEFAULT 'standard'
    CHECK (permission_policy IN ('standard', 'auto_review', 'full_access'));
UPDATE agent_messages SET permission_policy = (
    SELECT permission_policy FROM saved_message_policies WHERE saved_message_policies.id = agent_messages.id
);
DROP TABLE saved_message_policies;
