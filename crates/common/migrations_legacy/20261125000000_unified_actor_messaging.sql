ALTER TABLE agent_messages ADD COLUMN mission_id TEXT;
ALTER TABLE agent_messages ADD COLUMN root_chat_conversation_id TEXT;
ALTER TABLE agent_messages ADD COLUMN root_run_id TEXT;
ALTER TABLE agent_messages ADD COLUMN kind TEXT NOT NULL DEFAULT 'request';
ALTER TABLE agent_messages ADD COLUMN expected_proof TEXT;
ALTER TABLE agent_messages ADD COLUMN boundaries TEXT;
ALTER TABLE agent_messages ADD COLUMN oversight_override TEXT;
ALTER TABLE agent_messages ADD COLUMN artifact_refs_json TEXT;
ALTER TABLE agent_messages ADD COLUMN hop_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_messages ADD COLUMN permission_verified INTEGER NOT NULL DEFAULT 0;

CREATE INDEX idx_agent_messages_mission
  ON agent_messages(mission_id, created_at ASC);
