-- Existing tasks retain their goal and have no file grants.
ALTER TABLE tasks ADD COLUMN title TEXT;
ALTER TABLE tasks ADD COLUMN files TEXT NOT NULL DEFAULT '[]' CHECK (json_type(files) = 'array');

-- Bind reads to a specific local file revision and device grant. Never put
-- grant material in the task view, chat, model context or Board response.
CREATE TABLE task_file_access (
    task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    local_id TEXT NOT NULL,
    size INTEGER NOT NULL,
    modified_at TEXT NOT NULL,
    grant_hash TEXT NOT NULL,
    PRIMARY KEY (task_id, path)
);

-- A device lease cannot outlive the task run that requested the read.
-- Keep the original run ID on the job even when the task rotates chats.
ALTER TABLE space_local_jobs ADD COLUMN task_run_id TEXT;
CREATE INDEX task_device_jobs ON space_local_jobs(task_run_id) WHERE task_run_id IS NOT NULL;
CREATE VIEW live_task_jobs AS
SELECT j.id FROM space_local_jobs j
JOIN tasks t ON j.task_run_id=t.run_id AND j.actor=t.assignee_bot_id
            AND j.conversation=t.execution_conversation_id
JOIN task_file_access a ON a.task_id=t.task_id AND a.path=j.path
            AND a.local_id=j.local_id AND a.size=j.size AND a.modified_at=j.modified_at
            AND a.grant_hash=j.grant_hash
JOIN space_local_entries e ON e.space_id=j.space_id AND e.path=j.path AND e.local_id=j.local_id
            AND e.size=j.size AND e.modified_at=j.modified_at AND e.active=1
JOIN space_local_grants g ON g.space_id=j.space_id AND g.token_hash=j.grant_hash
WHERE t.status='in_progress' AND t.lease_expires_at>unixepoch()
  AND j.kind IN ('read','frames','sound','verify');

CREATE TRIGGER revoke_task_device_jobs AFTER UPDATE OF run_id ON tasks
WHEN OLD.run_id IS NOT NULL AND OLD.run_id IS NOT NEW.run_id
BEGIN
    UPDATE space_local_jobs SET state='invalidated', lease_id=NULL, lease_until=NULL
    WHERE task_run_id=OLD.run_id AND state IN ('waiting_for_device','running');
END;
