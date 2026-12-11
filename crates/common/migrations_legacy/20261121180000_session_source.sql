-- Renames the stored source of deliberately opened general sessions.
-- Contract: features/chat.md, "Main plus deliberately opened general sessions".

UPDATE conversations SET source = 'session' WHERE source = 'mobile';
