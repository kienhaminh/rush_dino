-- Keep Telegram group history for review while exposing only groups and topics that still have a bot.
CREATE VIEW current_channels AS
SELECT c.*
FROM channels c
WHERE c.platform <> 'telegram'
   OR c.kind NOT IN ('group', 'topic')
   OR EXISTS (SELECT 1 FROM channel_seats s WHERE s.channel_id = c.id);
