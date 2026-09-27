-- When the current pause began; NULL while the Plan is not paused.
ALTER TABLE works ADD COLUMN paused_at TEXT;
UPDATE works SET paused_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE state = 'waiting_for_input';
