-- The Epoch a conversation is bound to, and when it was bound.
CREATE TABLE conversation_epochs (
  conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL
);
