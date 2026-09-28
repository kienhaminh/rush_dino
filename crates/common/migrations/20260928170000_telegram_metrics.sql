ALTER TABLE telegram_updates ADD COLUMN response_reason TEXT;
ALTER TABLE telegram_updates ADD COLUMN dispatched_at TEXT;
ALTER TABLE telegram_updates ADD COLUMN completed_at TEXT;
ALTER TABLE telegram_outbox ADD COLUMN sent_at TEXT;

CREATE INDEX idx_telegram_updates_created_at
  ON telegram_updates(created_at);

CREATE INDEX idx_telegram_updates_conversation_created_at
  ON telegram_updates(conversation_id, created_at DESC);

CREATE TABLE telegram_connection_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  bot_id INTEGER,
  state TEXT NOT NULL,
  error_category TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_telegram_connection_events_created_at
  ON telegram_connection_events(created_at);

CREATE TRIGGER telegram_runtime_status_state_event
AFTER UPDATE OF state ON telegram_runtime_status
WHEN OLD.state IS NOT NEW.state
BEGIN
  INSERT INTO telegram_connection_events (bot_id, state, error_category, created_at)
  VALUES (
    COALESCE(NEW.bot_id, OLD.bot_id),
    NEW.state,
    CASE NEW.last_error
      WHEN 'Telegram rejected the bot credentials.' THEN 'telegram_authentication_failed'
      WHEN 'Telegram returned a polling conflict. Check for another poller or an active webhook.' THEN 'polling_conflict'
      WHEN 'Telegram rate limited a request; delivery will retry.' THEN 'telegram_rate_limited'
      WHEN 'Telegram returned an invalid bot identity.' THEN 'invalid_telegram_bot_identity'
      WHEN 'Telegram returned an invalid API response.' THEN 'invalid_telegram_response'
      WHEN 'The Telegram HTTP client could not be initialized.' THEN 'telegram_client_unavailable'
      WHEN 'Telegram could not be reached.' THEN 'telegram_unreachable'
      WHEN 'Telegram rejected the request.' THEN 'telegram_error'
      ELSE NULL
    END,
    NEW.updated_at
  );
END;
