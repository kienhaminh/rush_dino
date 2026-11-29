-- Users never rate replies (ADR 0035): dreams find feedback in the message log, so the seen
-- record and Telegram's sent-message ids, kept only to map reactions back, are dropped.
DROP TABLE output_seen;

DROP INDEX idx_telegram_outbox_message;

ALTER TABLE telegram_outbox DROP COLUMN telegram_message_id;
