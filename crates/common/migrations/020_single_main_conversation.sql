-- Collapse every user-facing conversation into the single `main` conversation.
-- Other user conversations are deleted; internal agent conversations are kept.

INSERT OR IGNORE INTO conversations (id, title, kind, archived_at, created_at, updated_at)
VALUES ('main', 'Main', 'user', NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

DELETE FROM kanban_tasks WHERE parent_task_id IN (
  SELECT id FROM kanban_tasks WHERE conversation_id IN (
    SELECT id FROM conversations WHERE kind = 'user' AND id != 'main'
  )
);

DELETE FROM kanban_tasks WHERE conversation_id IN (
  SELECT id FROM conversations WHERE kind = 'user' AND id != 'main'
);

DELETE FROM runtime_runs WHERE conversation_id IN (
  SELECT id FROM conversations WHERE kind = 'user' AND id != 'main'
);

-- messages, tool_logs and usage_metrics cascade from conversations.
DELETE FROM conversations WHERE kind = 'user' AND id != 'main';

UPDATE gateway_sessions SET conversation_id = 'main';
