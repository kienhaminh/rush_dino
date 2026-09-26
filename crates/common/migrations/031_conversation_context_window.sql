-- Model that ran the last turn, and the first message it sees as context.
ALTER TABLE conversations ADD COLUMN context_model TEXT;
ALTER TABLE conversations ADD COLUMN context_start_id TEXT;
