-- Group participants read confirmed replies to a specific Telegram message before speaking.
CREATE INDEX idx_channel_messages_published_replies
    ON channel_messages(channel_id, reply_to_platform_message_id, bot_id)
    WHERE direction = 'out' AND state = 'sent';
