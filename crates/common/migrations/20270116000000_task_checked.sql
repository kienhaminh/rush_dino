-- What a bot says it checked in the result it handed in. NULL when it did not say.
ALTER TABLE task_evidence ADD COLUMN checked TEXT;
-- When the card last came back to its bot for saying nothing of the kind. Cleared once it closes.
ALTER TABLE bot_tasks ADD COLUMN check_asked_at TEXT;
