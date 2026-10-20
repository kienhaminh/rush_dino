-- Dreams start from the history a server already had when dreaming arrived (ADR 0035, #315):
-- the global scope and every existing Project without a checkpoint start at the newest message
-- and tool invocation, and their measurement at the newest message, so a first dream reads only
-- what is said after the upgrade. A Project created later has no earlier history and starts
-- at 0.
INSERT OR IGNORE INTO dream_checkpoints (scope, message_rowid, tool_rowid, measured_rowid, updated_at)
SELECT scope,
       (SELECT COALESCE(MAX(rowid), 0) FROM messages),
       (SELECT COALESCE(MAX(rowid), 0) FROM tool_invocations),
       (SELECT COALESCE(MAX(rowid), 0) FROM messages),
       strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT 'global' AS scope UNION ALL SELECT id FROM projects);
