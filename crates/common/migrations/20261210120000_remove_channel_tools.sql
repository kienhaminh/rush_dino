-- Channel turns use the bots' assigned tools; old per-channel choices no longer apply.
DROP VIEW current_channels;
ALTER TABLE channels DROP COLUMN tools;
CREATE VIEW current_channels AS
SELECT c.*
FROM channels c
WHERE c.platform <> 'telegram'
   OR c.kind NOT IN ('group', 'topic')
   OR EXISTS (SELECT 1 FROM channel_seats s WHERE s.channel_id = c.id);
