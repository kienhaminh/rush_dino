-- Retires the Telegram module. In-flight Telegram runs stop, Telegram conversations go with
-- their messages, and every Telegram table is dropped with its indexes and triggers.
UPDATE runtime_runs
SET state = 'aborted', abort_requested = 1, active_tool = NULL, queue_position = NULL,
    error = 'Telegram has been removed',
    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    completed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE state NOT IN ('completed', 'failed', 'aborted')
  AND conversation_id IN (SELECT id FROM conversations WHERE source = 'telegram');

DELETE FROM runtime_run_projects
WHERE origin_conversation_id IN (SELECT id FROM conversations WHERE source = 'telegram');
DELETE FROM conversations WHERE source = 'telegram';

DROP TABLE IF EXISTS telegram_connection_events;
DROP TABLE IF EXISTS telegram_paired_users;
DROP TABLE IF EXISTS telegram_pairing_sessions;
DROP TABLE IF EXISTS telegram_group_bindings;
DROP TABLE IF EXISTS telegram_outbox;
DROP TABLE IF EXISTS telegram_updates;
DROP TABLE IF EXISTS telegram_chat_bindings;
DROP TABLE IF EXISTS telegram_runtime_status;
DROP TABLE IF EXISTS telegram_bot_state;
