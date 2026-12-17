-- Replace the checked column in place. Rebuilding the parent table would
-- cascade deletes to notes, document reviews, waits and confirmations.
DROP TRIGGER task_wait_change;
DROP TRIGGER task_confirmation_reset;
DROP INDEX idx_bot_tasks_status_pos;
DROP INDEX idx_bot_tasks_agent;
ALTER TABLE bot_tasks ADD COLUMN new_status TEXT NOT NULL DEFAULT 'todo'
    CHECK (new_status IN ('todo', 'in_progress', 'needs_you', 'completed'));

UPDATE bot_tasks AS t SET new_status = CASE
    WHEN status = 'done' THEN 'completed'
    WHEN EXISTS (SELECT 1 FROM task_waits w WHERE w.task_id=t.id
        AND w.state IN ('waiting','overdue') AND w.waiting_for='operator'
        AND w.note_id IS NULL AND w.owner=t.assigned_agent)
      OR EXISTS (SELECT 1 FROM bot_task_notes n WHERE n.task_id=t.id AND n.kind='comment'
        AND n.author NOT IN ('operator','user','system')
        AND EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(n.mentions_json) THEN n.mentions_json END)
                    WHERE value='operator')
        AND NOT EXISTS (SELECT 1 FROM bot_task_notes a WHERE a.task_id=t.id AND a.kind='comment'
            AND a.author IN ('operator','user') AND (a.created_at,a.rowid) > (n.created_at,n.rowid)))
    THEN 'needs_you'
    WHEN status = 'backlog' THEN 'todo'
    ELSE 'in_progress' END;

ALTER TABLE bot_tasks DROP COLUMN status;
ALTER TABLE bot_tasks RENAME COLUMN new_status TO status;
CREATE INDEX idx_bot_tasks_status_pos ON bot_tasks(status, position ASC, updated_at DESC);
CREATE INDEX idx_bot_tasks_agent ON bot_tasks(assigned_agent, status);

-- An operator question may coexist with an outstanding peer dependency.
CREATE TRIGGER task_operator_question AFTER INSERT ON bot_task_notes
WHEN NEW.kind='comment' AND NEW.author NOT IN ('operator','user','system')
    AND EXISTS (SELECT 1 FROM json_each(NEW.mentions_json) WHERE value='operator')
BEGIN
    UPDATE bot_tasks SET status='needs_you',updated_at=NEW.created_at
        WHERE id=NEW.task_id AND status IN ('todo','in_progress');
END;
CREATE TRIGGER task_operator_reply AFTER INSERT ON bot_task_notes
WHEN NEW.kind='comment' AND NEW.author IN ('operator','user')
BEGIN
    UPDATE bot_tasks SET status='in_progress',updated_at=NEW.created_at
        WHERE id=NEW.task_id AND status='needs_you';
END;

CREATE TRIGGER task_wait_change AFTER UPDATE OF assigned_agent,status,last_message_id ON bot_tasks
WHEN NEW.assigned_agent IS NOT OLD.assigned_agent OR NEW.last_message_id IS NOT OLD.last_message_id
     OR (NEW.status <> OLD.status AND NEW.status IN ('todo','completed'))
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
CREATE TRIGGER task_confirmation_reset
AFTER UPDATE OF status, assigned_agent, title, description, expected_proof ON bot_tasks
WHEN NEW.status <> OLD.status OR NEW.assigned_agent IS NOT OLD.assigned_agent
  OR NEW.title <> OLD.title OR NEW.description <> OLD.description
  OR NEW.expected_proof IS NOT OLD.expected_proof
BEGIN
    DELETE FROM bot_task_confirmations WHERE task_id = NEW.id;
    INSERT INTO bot_task_confirmations(task_id)
        SELECT NEW.id WHERE NEW.status = 'completed' AND NEW.assigned_agent IS NOT NULL;
END;
