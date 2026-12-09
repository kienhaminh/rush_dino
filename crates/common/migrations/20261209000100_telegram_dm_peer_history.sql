-- Record the paired operator's exchange alongside each peer inbox message so history search
-- can read the DM after context compaction. Internal handoffs stay on their execution lanes.
CREATE TRIGGER telegram_dm_peer_history AFTER INSERT ON agent_messages
WHEN NEW.root_chat_conversation_id IS NOT NULL
 AND (
    (NEW.from_agent = 'operator' AND NEW.to_agent <> 'main'
        AND NEW.kind = 'request' AND NEW.reply_to_message_id IS NULL)
    OR
    (NEW.to_agent = 'operator' AND NEW.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM agent_messages request
        WHERE request.id = NEW.reply_to_message_id
          AND request.from_agent = 'operator' AND request.to_agent = NEW.from_agent
          AND request.root_chat_conversation_id = NEW.root_chat_conversation_id
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
 )
 AND EXISTS (
    SELECT 1 FROM conversations WHERE id = NEW.root_chat_conversation_id AND source = 'telegram_dm'
 )
BEGIN
    INSERT INTO messages (id, conversation_id, role, content, created_at)
    VALUES ('telegram-inbox:' || NEW.id, NEW.root_chat_conversation_id,
            CASE WHEN NEW.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
            NEW.content, NEW.created_at);
    UPDATE conversations SET updated_at = NEW.created_at WHERE id = NEW.root_chat_conversation_id;
END;
