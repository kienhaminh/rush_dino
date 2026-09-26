-- Every Epoch a conversation has been bound to, in order. Seeded with the
-- current bindings.
CREATE TABLE conversation_epoch_history (
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL
);
CREATE INDEX idx_conversation_epoch_history ON conversation_epoch_history(conversation_id, bound_at);
INSERT INTO conversation_epoch_history (conversation_id, epoch_id, bound_at)
SELECT conversation_id, epoch_id, bound_at FROM conversation_epochs;
