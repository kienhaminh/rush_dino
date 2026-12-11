-- An origin survives deletion of its conversation so delivery can be blocked, not redirected.
ALTER TABLE agent_loops ADD COLUMN origin_chat_id TEXT;
