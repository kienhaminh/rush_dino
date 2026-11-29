-- Telegram's id for each sent reply, so a `message_reaction` update maps back to the run
-- that produced the reply (ADR 0035 feedback capture). NULL for rows sent before this.
ALTER TABLE telegram_outbox ADD COLUMN telegram_message_id INTEGER;

CREATE INDEX idx_telegram_outbox_message
  ON telegram_outbox(bot_id, chat_id, telegram_message_id)
  WHERE telegram_message_id IS NOT NULL;
