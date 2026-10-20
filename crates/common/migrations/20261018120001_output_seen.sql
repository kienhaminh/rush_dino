-- Assistant replies the user saw: displayed on desktop, delivered on Telegram. Silence after a
-- reply counts as acceptance only when the reply is here (ADR 0035).
CREATE TABLE output_seen (
  message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL,
  channel TEXT NOT NULL CHECK (channel IN ('desktop', 'telegram')),
  seen_at TEXT NOT NULL
);
