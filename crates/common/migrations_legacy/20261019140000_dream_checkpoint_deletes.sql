-- Messages take rowid MAX(rowid)+1, so deleting the newest rows (clearing a session, deleting a
-- conversation) lets later messages reuse rowids a dream checkpoint already passed, and dreams
-- would never read them. Each delete lowers the checkpoints to the newest remaining message;
-- every message at or below it was already read. Nothing deletes tool invocations.
CREATE TRIGGER dream_checkpoints_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET message_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE message_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;
