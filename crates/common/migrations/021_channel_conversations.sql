-- Keep the historical `main` transcript intact, but mark its source as
-- ambiguous. New channels get separate owner-scoped conversations.
ALTER TABLE conversations ADD COLUMN owner_id TEXT NOT NULL DEFAULT 'local';
ALTER TABLE conversations ADD COLUMN source TEXT NOT NULL DEFAULT 'legacy';
ALTER TABLE conversations ADD COLUMN external_chat_id TEXT NOT NULL DEFAULT '';
ALTER TABLE conversations ADD COLUMN external_thread_id TEXT NOT NULL DEFAULT '';

UPDATE conversations
SET source = CASE WHEN kind = 'agent' THEN 'agent' ELSE 'legacy' END;

CREATE UNIQUE INDEX idx_conversations_identity
  ON conversations(owner_id, source, external_chat_id, external_thread_id)
  WHERE kind = 'user' AND external_chat_id != '';
CREATE INDEX idx_conversations_owner_source_updated
  ON conversations(owner_id, source, updated_at DESC);

-- Durable Work keeps conversation provenance for results and audit history.
-- Application checks return a useful error; the trigger closes deletion races.
CREATE TRIGGER conversations_restrict_durable_work_delete
BEFORE DELETE ON conversations
WHEN EXISTS (
  SELECT 1 FROM orchestration_works
  WHERE conversation_id = OLD.id
)
BEGIN
  SELECT RAISE(ABORT, 'conversation is referenced by durable Work');
END;

INSERT OR IGNORE INTO conversations
  (id, title, kind, archived_at, created_at, updated_at, owner_id, source,
   external_chat_id, external_thread_id)
VALUES
  ('desktop', 'Desktop', 'user', NULL,
   strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
   strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 'local', 'desktop', '', ''),
  ('mobile', 'Mobile', 'user', NULL,
   strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
   strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 'local', 'mobile', '', '');

-- Existing gateway sessions only pointed at the mixed `main` transcript. Give
-- each persisted source/chat identity an empty, correctly-scoped conversation;
-- no old message is copied because its provenance cannot be established.
INSERT OR IGNORE INTO conversations
  (id, title, kind, archived_at, created_at, updated_at, owner_id, source,
   external_chat_id, external_thread_id)
SELECT
  'gateway-' || lower(hex(randomblob(16))),
  channel_id || ' conversation', 'user', NULL, last_active, last_active,
  'local', channel_id, sender_id, ''
FROM gateway_sessions;

ALTER TABLE gateway_sessions RENAME TO gateway_sessions_old;
CREATE TABLE gateway_sessions (
  id TEXT PRIMARY KEY,
  owner_id TEXT NOT NULL DEFAULT 'local',
  channel_id TEXT NOT NULL,
  sender_id TEXT NOT NULL,
  external_thread_id TEXT NOT NULL DEFAULT '',
  conversation_id TEXT NOT NULL,
  last_active TEXT NOT NULL,
  last_run_id TEXT,
  last_delivery_at TEXT,
  last_error TEXT,
  UNIQUE(owner_id, channel_id, sender_id, external_thread_id)
);

INSERT INTO gateway_sessions
  (id, owner_id, channel_id, sender_id, external_thread_id, conversation_id,
   last_active, last_run_id, last_delivery_at, last_error)
SELECT
  id, 'local', channel_id, sender_id, '', conversation_id,
  last_active, last_run_id, last_delivery_at, last_error
FROM gateway_sessions_old;

UPDATE gateway_sessions
SET conversation_id = (
  SELECT id FROM conversations
  WHERE conversations.owner_id = gateway_sessions.owner_id
    AND conversations.source = gateway_sessions.channel_id
    AND conversations.external_chat_id = gateway_sessions.sender_id
    AND conversations.external_thread_id = gateway_sessions.external_thread_id
    AND conversations.kind = 'user'
);

DROP TABLE gateway_sessions_old;
CREATE INDEX idx_gateway_sessions_last_active
  ON gateway_sessions(last_active DESC);
