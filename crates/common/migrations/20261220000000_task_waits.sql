-- One live dependency per card. Its notes preserve earlier handoffs.
CREATE TABLE task_waits (
    task_id TEXT PRIMARY KEY REFERENCES bot_tasks(id) ON DELETE CASCADE,
    owner TEXT NOT NULL,
    waiting_for TEXT NOT NULL,
    dependency_id TEXT,
    review_id TEXT,
    reason TEXT NOT NULL,
    due_at TEXT,
    state TEXT NOT NULL CHECK (state IN ('waiting','overdue','cancelled','resumed')),
    outcome TEXT,
    note_id TEXT,
    wake_id TEXT,
    reminder_id TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX task_wait_pending ON task_waits(state, due_at);
CREATE INDEX task_wait_dependency ON task_waits(dependency_id);

CREATE TRIGGER task_wait_note AFTER INSERT ON bot_task_notes
WHEN NEW.author <> 'system'
BEGIN
    UPDATE task_waits SET note_id=NEW.id
      WHERE task_id=NEW.task_id AND waiting_for=NEW.author AND state IN ('waiting','overdue')
        AND dependency_id IS NULL AND review_id IS NULL;
END;

-- Explicit changes supersede an old wait, even when the same bot is reassigned later.
CREATE TRIGGER task_wait_change AFTER UPDATE OF assigned_agent,status,last_message_id ON bot_tasks
WHEN NEW.assigned_agent IS NOT OLD.assigned_agent OR NEW.last_message_id IS NOT OLD.last_message_id
     OR NEW.status <> OLD.status
BEGIN
    UPDATE agent_messages SET state='failed',read=1,failure_reason='Board assignment changed'
      WHERE state='pending' AND id IN (
        SELECT wake_id FROM task_waits WHERE task_id=NEW.id AND (wake_id IS NOT NEW.last_message_id
             OR NEW.status <> 'in_progress' OR NEW.assigned_agent IS NOT owner)
        UNION SELECT reminder_id FROM task_waits WHERE task_id=NEW.id
          OR (dependency_id=NEW.id AND NEW.assigned_agent IS NOT OLD.assigned_agent));
    UPDATE task_waits SET state='cancelled',outcome='Assignment or status changed'
      WHERE task_id=NEW.id AND state IN ('waiting','overdue');
    UPDATE task_waits SET state='cancelled',outcome='Dependency reassigned'
      WHERE dependency_id=NEW.id AND state IN ('waiting','overdue') AND NEW.assigned_agent IS NOT OLD.assigned_agent;
END;
CREATE TRIGGER task_wait_delete BEFORE DELETE ON bot_tasks
BEGIN
    UPDATE agent_messages SET state='failed',read=1,failure_reason='Board task deleted'
      WHERE state='pending' AND id IN (
        SELECT wake_id FROM task_waits WHERE task_id=OLD.id
        UNION SELECT reminder_id FROM task_waits WHERE task_id=OLD.id OR dependency_id=OLD.id);
    UPDATE task_waits SET state='cancelled',outcome='Dependency deleted'
      WHERE dependency_id=OLD.id AND state IN ('waiting','overdue');
END;
