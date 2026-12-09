-- The same chat can receive other messages before Main sends progress or a final reply.
CREATE TABLE channel_turn_runs (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    inbound_id TEXT NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE
);

CREATE INDEX idx_channel_turn_runs_inbound ON channel_turn_runs(inbound_id);

-- Telegram orders public messages by numeric id within a chat. The gateway stores
-- ids as text because other platform adapters may use a different format.
CREATE INDEX idx_channel_messages_telegram_order ON channel_messages(channel_id,
    CASE WHEN platform_message_id <> '' AND platform_message_id NOT GLOB '*[^0-9]*'
         THEN CAST(platform_message_id AS INTEGER) END);

CREATE VIEW telegram_group_dialogue AS
SELECT m.channel_id, m.rowid AS position,
       CASE WHEN m.platform_message_id <> '' AND m.platform_message_id NOT GLOB '*[^0-9]*'
            THEN CAST(m.platform_message_id AS INTEGER) END AS message_number,
       m.platform_message_id, m.reply_to_platform_message_id,
       CASE m.direction WHEN 'in' THEN m.created_at ELSE m.updated_at END AS visible_at,
       m.direction,
       CASE m.direction WHEN 'in' THEN COALESCE(NULLIF(m.sender_name,''),m.sender_user_id,'Unknown')
            ELSE COALESCE(b.display_name,m.bot_id,'Unknown bot') END AS speaker,
       CASE m.direction WHEN 'in' THEN m.sender_user_id ELSE m.bot_id END AS speaker_id,
       m.text
FROM channel_messages m
JOIN channels c ON c.id=m.channel_id AND c.platform='telegram'
    AND c.kind IN ('group','topic') AND c.state='active'
LEFT JOIN bots b ON b.id=m.bot_id
WHERE m.error IS NULL AND m.platform_message_id IS NOT NULL
  AND ((m.direction='out' AND m.state='sent') OR
       (m.direction='in' AND m.state='routed' AND NOT EXISTS (
           SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
             AND p.platform_user_id=m.sender_user_id AND p.role='blocked')));
