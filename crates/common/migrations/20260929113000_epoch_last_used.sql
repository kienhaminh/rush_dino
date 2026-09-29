ALTER TABLE prompt_epochs ADD COLUMN last_used_at TEXT NOT NULL DEFAULT '';
UPDATE prompt_epochs SET last_used_at = created_at;
