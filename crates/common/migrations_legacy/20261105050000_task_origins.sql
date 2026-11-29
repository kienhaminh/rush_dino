-- Preserve a Task's validated user-conversation origin for linked outcomes (ADR 0090).
ALTER TABLE tasks ADD COLUMN origin_conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL;
