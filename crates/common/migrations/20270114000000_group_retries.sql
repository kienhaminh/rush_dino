-- A turn that ends in an error in a group goes back to the same bot once, after a pause, before
-- its part moves to another bot.

-- The dispatcher leaves a waiting message alone until then. NULL is ready at once.
ALTER TABLE agent_messages ADD COLUMN not_before TEXT;
-- A failure of this turn stands: it was tried twice, or another try cannot help.
ALTER TABLE group_wakes ADD COLUMN last_try INTEGER NOT NULL DEFAULT 0 CHECK (last_try IN (0, 1));
