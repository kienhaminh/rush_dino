-- Prompt variant the conversation's Epoch was built for.
ALTER TABLE conversation_epochs ADD COLUMN variant TEXT NOT NULL DEFAULT 'operator';
