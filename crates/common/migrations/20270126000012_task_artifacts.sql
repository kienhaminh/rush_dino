-- Device capabilities never travel with exported task history.
CREATE TABLE task_artifact_access (
  task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL,
  path TEXT NOT NULL,
  region TEXT NOT NULL,
  local_id TEXT NOT NULL,
  grant_hash TEXT NOT NULL,
  PRIMARY KEY(task_id,revision,path,region)
);
CREATE TABLE task_artifact_results (
  task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL,
  path TEXT NOT NULL,
  region TEXT NOT NULL,
  local_id TEXT NOT NULL,
  modified_at TEXT NOT NULL,
  operation_id TEXT NOT NULL,
  PRIMARY KEY(task_id,revision,path,region)
);
ALTER TABLE space_local_jobs ADD COLUMN edit_region TEXT;
ALTER TABLE space_local_jobs ADD COLUMN edit_file_id TEXT;
CREATE VIEW active_artifact_access AS
SELECT t.run_id,t.assignee_bot_id,t.execution_conversation_id,a.*,g.space_id,e.modified_at,e.size
FROM tasks t JOIN task_artifact_access a USING(task_id,revision)
JOIN space_local_grants g ON g.token_hash=a.grant_hash
LEFT JOIN space_local_entries e ON e.space_id=g.space_id AND e.path=a.path AND e.active=1
WHERE ((a.local_id='' AND e.local_id IS NULL) OR e.local_id=a.local_id) AND t.status='in_progress' AND t.lease_expires_at>unixepoch()
AND NOT EXISTS (SELECT 1 FROM runtime_runs r WHERE r.id=t.run_id AND (r.abort_requested=1 OR r.state IN ('aborted','failed','completed')));
DROP VIEW live_task_jobs;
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
  AND NOT EXISTS (SELECT 1 FROM runtime_runs r WHERE r.id=t.run_id AND (r.abort_requested=1 OR r.state IN ('aborted','failed','completed')))
  AND j.kind IN ('read','frames','sound','verify')
UNION
SELECT j.id FROM space_local_jobs j JOIN active_artifact_access a
ON j.task_run_id=a.run_id AND j.actor=a.assignee_bot_id AND j.conversation=a.execution_conversation_id
AND j.space_id=a.space_id AND j.path=a.path AND j.grant_hash=a.grant_hash
WHERE (j.kind='read' AND j.local_id=a.local_id AND j.modified_at=a.modified_at AND j.size=a.size)
 OR (j.kind='create' AND j.local_id LIKE 'write:%' AND a.region='' AND
       (a.local_id='' OR (j.state='completed' AND a.local_id=j.edit_file_id)))
 OR (j.kind='create' AND j.local_id LIKE 'edit:%' AND a.local_id=j.edit_file_id AND (a.region='' OR a.region=j.edit_region));
