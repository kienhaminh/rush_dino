-- Existing Done cards have no review request and never expire retroactively.
CREATE TABLE bot_task_confirmations (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    review_token TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    confirmed_by TEXT,
    confirmed_at TEXT,
    CHECK ((confirmed_by IS NULL) = (confirmed_at IS NULL))
);

-- Each completion has a distinct receipt, even if two turns finish in the same millisecond.
CREATE TRIGGER task_confirmation_reset
AFTER UPDATE OF status, assigned_agent, title, description, expected_proof ON bot_tasks
WHEN NEW.status <> OLD.status OR NEW.assigned_agent IS NOT OLD.assigned_agent
  OR NEW.title <> OLD.title OR NEW.description <> OLD.description
  OR NEW.expected_proof IS NOT OLD.expected_proof
BEGIN
    DELETE FROM bot_task_confirmations WHERE task_id = NEW.id;
    INSERT INTO bot_task_confirmations(task_id)
        SELECT NEW.id WHERE NEW.status = 'done' AND NEW.assigned_agent IS NOT NULL;
END;
