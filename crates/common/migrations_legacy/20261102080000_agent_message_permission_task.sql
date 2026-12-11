-- Preserve the operator task for queued Auto Review runs across recovery.
ALTER TABLE agent_messages ADD COLUMN permission_task TEXT;
