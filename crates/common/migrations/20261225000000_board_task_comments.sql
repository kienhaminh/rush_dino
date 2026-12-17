ALTER TABLE bot_task_notes ADD COLUMN kind TEXT NOT NULL DEFAULT 'comment';
ALTER TABLE bot_task_notes ADD COLUMN reply_to_note_id TEXT;
ALTER TABLE bot_task_notes ADD COLUMN mentions_json TEXT;

UPDATE bot_task_notes SET kind = 'system_event' WHERE author = 'system';
