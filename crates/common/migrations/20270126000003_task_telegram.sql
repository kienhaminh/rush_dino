-- Preserve the original address before the inbox worker can claim a channel turn.
CREATE TABLE task_external_sources (
    receipt_id TEXT PRIMARY KEY,
    origin TEXT NOT NULL
);

CREATE TRIGGER task_channel_source AFTER INSERT ON channel_message_turns
BEGIN
    INSERT INTO task_external_sources(receipt_id,origin)
    SELECT NEW.agent_message_id,json_object(
        'channel','channel','accountId',substr(a.connection_id,10),
        'conversationId',c.id,'threadId',NULLIF(c.external_thread_id,''),
        'sourceMessageId',m.id,'requesterId',m.sender_user_id,'replyBotId',NEW.bot_id,
        'chatId',c.external_chat_id,'platformMessageId',m.platform_message_id)
    FROM channel_messages m JOIN channels c ON c.id=m.channel_id
    JOIN context_channel_accounts a ON a.inbound_id=m.id AND a.recipient=NEW.bot_id
    WHERE m.id=NEW.inbound_id AND m.direction='in' AND m.indirect=0 AND m.sender_user_id IS NOT NULL
      AND c.platform='telegram' AND a.connection_id LIKE 'telegram:%' AND m.platform_message_id IS NOT NULL;
END;

-- A NULL acknowledgement may represent a successful send followed by a crash.
-- It must never be treated as an unsent part.
CREATE TABLE task_telegram_parts (
    delivery_id TEXT NOT NULL,
    part INTEGER NOT NULL,
    platform_message_id TEXT,
    PRIMARY KEY(delivery_id,part)
);
