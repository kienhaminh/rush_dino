-- Project direct Home exchanges into searchable user history without mixing execution lanes.
-- Only these authored messages can be carried across the operator's two chat surfaces.
CREATE VIEW operator_chat_dialogue AS
SELECT rowid AS position, conversation_id, role, content, created_at FROM messages
WHERE role IN ('user','assistant') AND (tool_calls IS NULL OR tool_calls IN ('','[]','null'))
  AND trim(content)<>'' AND content NOT LIKE '[Started by agent %';

INSERT OR IGNORE INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
SELECT 'desktop-peer:' || to_agent, to_agent, 'user', 'local', 'desktop_peer',
       MIN(created_at), MAX(created_at)
FROM agent_messages
WHERE from_agent = 'operator' AND to_agent <> 'main' AND to_agent <> 'operator'
  AND root_chat_conversation_id IS NULL AND kind = 'request' AND reply_to_message_id IS NULL
GROUP BY to_agent;

INSERT OR IGNORE INTO messages (id, conversation_id, role, content, created_at)
SELECT 'desktop-inbox:' || m.id,
       'desktop-peer:' || CASE WHEN m.from_agent = 'operator' THEN m.to_agent ELSE m.from_agent END,
       CASE WHEN m.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
       m.content, m.created_at
FROM agent_messages m
WHERE m.root_chat_conversation_id IS NULL AND (
    (m.from_agent = 'operator' AND m.to_agent <> 'main' AND m.to_agent <> 'operator'
     AND m.kind = 'request' AND m.reply_to_message_id IS NULL)
    OR (m.to_agent = 'operator' AND m.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM agent_messages request
        WHERE request.id = m.reply_to_message_id AND request.from_agent = 'operator'
          AND request.to_agent = m.from_agent AND request.to_agent <> 'main'
          AND request.to_agent <> 'operator' AND request.root_chat_conversation_id IS NULL
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
);

UPDATE conversations SET updated_at = COALESCE(
    (SELECT MAX(created_at) FROM messages WHERE conversation_id = conversations.id), updated_at)
WHERE source = 'desktop_peer';

CREATE TRIGGER desktop_peer_history AFTER INSERT ON agent_messages
WHEN NEW.root_chat_conversation_id IS NULL AND (
    (NEW.from_agent = 'operator' AND NEW.to_agent <> 'main' AND NEW.to_agent <> 'operator'
     AND NEW.kind = 'request' AND NEW.reply_to_message_id IS NULL)
    OR (NEW.to_agent = 'operator' AND NEW.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM agent_messages request
        WHERE request.id = NEW.reply_to_message_id AND request.from_agent = 'operator'
          AND request.to_agent = NEW.from_agent AND request.to_agent <> 'main'
          AND request.to_agent <> 'operator' AND request.root_chat_conversation_id IS NULL
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
)
BEGIN
    INSERT OR IGNORE INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
    VALUES ('desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            'user', 'local', 'desktop_peer', NEW.created_at, NEW.created_at);
    INSERT OR IGNORE INTO messages (id, conversation_id, role, content, created_at)
    VALUES ('desktop-inbox:' || NEW.id,
            'desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            CASE WHEN NEW.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
            NEW.content, NEW.created_at);
    UPDATE conversations SET updated_at = MAX(updated_at, NEW.created_at)
    WHERE id = 'desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END;
END;
