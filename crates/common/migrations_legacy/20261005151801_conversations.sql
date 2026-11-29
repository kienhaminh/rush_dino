CREATE TABLE conversations (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'user',
  owner_id TEXT NOT NULL DEFAULT 'local',
  source TEXT NOT NULL,
  archived_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  context_model TEXT,
  context_start_id TEXT,
  context_summary TEXT,
  project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
  background_kind TEXT
);

CREATE INDEX idx_conversations_owner_source_updated
  ON conversations(owner_id, source, updated_at DESC);

CREATE INDEX idx_conversations_project_updated ON conversations(project_id, updated_at DESC);

CREATE TRIGGER conversations_restrict_work_delete
BEFORE DELETE ON conversations
WHEN EXISTS (SELECT 1 FROM works WHERE conversation_id = OLD.id)
BEGIN
  SELECT RAISE(ABORT, 'conversation is referenced by durable Work');
END;

INSERT INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
VALUES ('desktop', 'Desktop', 'user', 'local', 'desktop',
  strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE messages (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  role TEXT NOT NULL,
  content TEXT NOT NULL,
  tool_calls TEXT,
  rich_content TEXT,
  thinking TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_messages_conversation_created
  ON messages(conversation_id, created_at);
