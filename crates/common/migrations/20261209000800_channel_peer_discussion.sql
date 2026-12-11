-- Delivery choices belong to one admitted bot turn. The human root bounds public handoffs.
CREATE TABLE channel_delivery_choices (
    receipt_id TEXT PRIMARY KEY NOT NULL REFERENCES channel_message_turns(agent_message_id) ON DELETE CASCADE,
    next_bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL,
    reply_to_message_id TEXT
);

ALTER TABLE channel_messages ADD COLUMN discussion_root_id TEXT REFERENCES channel_messages(id) ON DELETE SET NULL;
ALTER TABLE channel_messages ADD COLUMN telegram_reply_to TEXT;
ALTER TABLE channel_messages ADD COLUMN next_bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL;
ALTER TABLE channel_messages ADD COLUMN peer_wake_done INTEGER NOT NULL DEFAULT 0 CHECK (peer_wake_done IN (0,1));

CREATE INDEX idx_channel_messages_peer_root ON channel_messages(discussion_root_id)
    WHERE discussion_root_id IS NOT NULL;
CREATE INDEX idx_channel_messages_peer_wake ON channel_messages(updated_at)
    WHERE direction='out' AND state='sent' AND next_bot_id IS NOT NULL AND peer_wake_done=0;

DROP VIEW telegram_group_dialogue;
CREATE VIEW telegram_group_dialogue AS
SELECT m.channel_id, m.rowid AS position,
       CASE WHEN m.platform_message_id <> '' AND m.platform_message_id NOT GLOB '*[^0-9]*'
            THEN CAST(m.platform_message_id AS INTEGER) END AS message_number,
       m.platform_message_id, m.reply_to_platform_message_id, m.telegram_reply_to,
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
