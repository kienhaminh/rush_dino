-- Rename legacy OpenClaw/internal tables to canonical domain names from GLOSSARY.md
-- and migrate stored 'project:' scope prefixes to 'space:'.
-- Keeps existing data formats (e.g. channel_messages.source_ref 'agent_message:*') intact.

-- 1. Drop triggers and views that reference tables being renamed.
DROP TRIGGER IF EXISTS telegram_dm_peer_history;
DROP TRIGGER IF EXISTS desktop_peer_history;
DROP TRIGGER IF EXISTS bot_experience_reply_insert;
DROP TRIGGER IF EXISTS bot_experience_run_insert;
DROP TRIGGER IF EXISTS bot_experience_run_update;
DROP TRIGGER IF EXISTS bot_experience_post_insert;
DROP TRIGGER IF EXISTS bot_experience_post_update;
DROP TRIGGER IF EXISTS group_bot_deleted;
DROP TRIGGER IF EXISTS task_wait_delete;
DROP TRIGGER IF EXISTS task_wait_change;
DROP TRIGGER IF EXISTS heartbeat_supersede_check;
DROP TRIGGER IF EXISTS heartbeat_block_check;
DROP VIEW IF EXISTS bot_experience_unprocessed_signals;
DROP VIEW IF EXISTS bot_experience_signals;

-- 2. Rename legacy tables (SQLite rewrites FK REFERENCES and index targets automatically).
ALTER TABLE agent_loops RENAME TO routines;
ALTER TABLE agent_loop_runs RENAME TO routine_runs;
ALTER TABLE agent_loop_goals RENAME TO routine_goals;
ALTER TABLE agent_loop_occurrences RENAME TO routine_occurrences;
ALTER TABLE heartbeat_goals RENAME TO task_follow_ups;
ALTER TABLE heartbeat_checks RENAME TO task_follow_up_checks;
ALTER TABLE mission_folders RENAME TO space_bindings;
ALTER TABLE bot_seat_notes RENAME TO bot_notes;
ALTER TABLE context_hub_sources RENAME TO context_sources;
ALTER TABLE context_hub_pieces RENAME TO context_source_pieces;
ALTER TABLE knowledge_revisions RENAME TO policy_revisions;
ALTER TABLE agent_messages RENAME TO bot_messages;

-- 3. Recreate views and triggers against the renamed tables.
CREATE VIEW bot_experience_signals AS
SELECT 'run' AS event_kind, r.id AS event_id, b.id AS bot_id, 'office' AS source_kind,
       r.id AS source_id, 'run:' || r.id AS request_id
FROM runtime_runs r JOIN conversations c ON c.id=r.conversation_id JOIN bots b ON b.is_main=1
WHERE r.kind='assistant' AND r.state='completed' AND r.source IS NULL AND r.parent_run_id IS NULL
  AND c.kind='user' AND c.source IN ('desktop','session','telegram_dm')
  AND r.input_text NOT LIKE '[Started by agent %' AND julianday(r.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'reply', a.id, b.id, 'private_inbox', q.id, 'inbox:' || q.id
FROM bot_messages a JOIN bot_messages q ON q.id=a.reply_to_message_id
JOIN bots b ON b.id=a.from_agent AND b.id=q.to_agent
WHERE a.kind='deliverable' AND a.to_agent='operator' AND q.from_agent='operator'
  AND q.kind='request' AND julianday(q.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'post', o.id, b.id, 'channel_inbox', q.id, 'inbox:' || q.id
FROM channel_messages o JOIN bot_messages a ON a.id=substr(o.source_ref,15)
JOIN bot_messages q ON q.id=a.reply_to_message_id JOIN bots b ON b.id=q.to_agent
WHERE o.direction='out' AND o.state='sent' AND o.source_ref GLOB 'agent_message:*'
  AND a.from_agent=b.id AND o.bot_id=b.id AND julianday(q.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'post', o.id, b.id, 'channel_run', n.run_id,
       COALESCE('inbox:' || t.agent_message_id, 'run:' || n.run_id)
FROM channel_messages o JOIN user_notifications n ON n.id=substr(o.source_ref,14)
JOIN channel_turn_runs tr ON tr.run_id=n.run_id JOIN bots b ON b.is_main=1
LEFT JOIN channel_message_turns t ON t.inbound_id=tr.inbound_id AND t.bot_id=b.id
WHERE o.direction='out' AND o.state='sent' AND o.source_ref GLOB 'notification:*'
  AND o.bot_id=b.id AND julianday(o.created_at)>=julianday(b.created_at);

CREATE VIEW bot_experience_unprocessed_signals AS
SELECT s.* FROM bot_experience_signals s
WHERE NOT EXISTS (SELECT 1 FROM bot_experience_processed p
                  WHERE p.bot_id=s.bot_id AND p.request_id=s.request_id);

CREATE TRIGGER telegram_dm_peer_history AFTER INSERT ON bot_messages
WHEN NEW.root_chat_conversation_id IS NOT NULL
 AND (
    (NEW.from_agent = 'operator' AND NEW.to_agent <> (SELECT id FROM bots WHERE is_main=1)
        AND NEW.kind = 'request' AND NEW.reply_to_message_id IS NULL)
    OR
    (NEW.to_agent = 'operator' AND NEW.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM bot_messages request
        WHERE request.id = NEW.reply_to_message_id
          AND request.from_agent = 'operator' AND request.to_agent = NEW.from_agent
          AND request.root_chat_conversation_id = NEW.root_chat_conversation_id
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
 )
 AND EXISTS (
    SELECT 1 FROM conversations WHERE id = NEW.root_chat_conversation_id AND source = 'telegram_dm'
 )
BEGIN
    INSERT INTO messages (id, conversation_id, role, content, created_at)
    VALUES ('telegram-inbox:' || NEW.id, NEW.root_chat_conversation_id,
            CASE WHEN NEW.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
            NEW.content, NEW.created_at);
    UPDATE conversations SET updated_at = NEW.created_at WHERE id = NEW.root_chat_conversation_id;
END;

CREATE TRIGGER desktop_peer_history AFTER INSERT ON bot_messages
WHEN NEW.root_chat_conversation_id IS NULL AND (
    (NEW.from_agent = 'operator' AND NEW.to_agent <> (SELECT id FROM bots WHERE is_main=1) AND NEW.to_agent <> 'operator'
     AND NEW.kind = 'request' AND NEW.reply_to_message_id IS NULL)
    OR (NEW.to_agent = 'operator' AND NEW.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM bot_messages request
        WHERE request.id = NEW.reply_to_message_id AND request.from_agent = 'operator'
          AND request.to_agent = NEW.from_agent AND request.to_agent <> (SELECT id FROM bots WHERE is_main=1)
          AND request.to_agent <> 'operator' AND request.root_chat_conversation_id IS NULL
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
)
BEGIN
    INSERT OR IGNORE INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
    VALUES ('desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            'user', 'local', 'desktop_peer', NEW.created_at, NEW.created_at);
    INSERT OR IGNORE INTO messages (id, conversation_id, role, content, created_at)
    VALUES ('desktop-inbox:' || NEW.id,
            'desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            CASE WHEN NEW.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
            NEW.content, NEW.created_at);
    UPDATE conversations SET updated_at = MAX(updated_at, NEW.created_at)
    WHERE id = 'desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END;
END;

CREATE TRIGGER bot_experience_reply_insert AFTER INSERT ON bot_messages
WHEN NEW.kind='deliverable' AND NEW.to_agent='operator'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='reply' AND event_id=NEW.id;
END;

CREATE TRIGGER bot_experience_run_insert AFTER INSERT ON runtime_runs
WHEN NEW.kind='assistant' AND NEW.state='completed'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='run' AND event_id=NEW.id;
END;

CREATE TRIGGER bot_experience_run_update AFTER UPDATE OF state ON runtime_runs
WHEN NEW.kind='assistant' AND NEW.state='completed'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='run' AND event_id=NEW.id;
END;

CREATE TRIGGER bot_experience_post_insert AFTER INSERT ON channel_messages
WHEN NEW.direction='out' AND NEW.state='sent'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='post' AND event_id=NEW.id;
END;

CREATE TRIGGER bot_experience_post_update AFTER UPDATE OF state ON channel_messages
WHEN NEW.direction='out' AND NEW.state='sent'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='post' AND event_id=NEW.id;
END;

CREATE TRIGGER heartbeat_supersede_check AFTER UPDATE OF generation ON task_follow_ups
WHEN OLD.generation <> NEW.generation BEGIN
 UPDATE task_follow_up_checks SET state='superseded', updated_at=NEW.updated_at
 WHERE goal_id=OLD.id AND generation=OLD.generation AND state IN ('queued','retry');
END;

CREATE TRIGGER heartbeat_block_check AFTER UPDATE OF status ON task_follow_ups
WHEN NEW.status='waiting_input' BEGIN
 UPDATE task_follow_up_checks SET state='blocked', error=NEW.blocker, updated_at=NEW.updated_at
 WHERE goal_id=NEW.id AND generation=NEW.generation AND state IN ('queued','retry');
END;

CREATE TRIGGER group_bot_deleted AFTER DELETE ON bots BEGIN
    UPDATE group_wakes SET cancelled=1 WHERE bot_id=OLD.id;
    UPDATE bot_messages SET state='failed', failure_reason='removed from group'
      WHERE state IN ('pending','processing') AND id IN
        (SELECT message_id FROM group_wakes WHERE bot_id=OLD.id);
    INSERT OR IGNORE INTO group_members(group_id,bot_id)
      SELECT id,(SELECT id FROM bots WHERE is_main=1) FROM group_chats
      WHERE lead=OLD.id AND EXISTS(SELECT 1 FROM bots WHERE is_main=1);
    UPDATE group_chats SET lead=(SELECT id FROM bots WHERE is_main=1),
      updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE lead=OLD.id;
    DELETE FROM group_members WHERE bot_id=OLD.id;
END;

CREATE TRIGGER task_wait_delete BEFORE DELETE ON bot_tasks
BEGIN
    UPDATE bot_messages SET state='failed',read=1,failure_reason='Board task deleted'
      WHERE state='pending' AND id IN (
        SELECT wake_id FROM task_waits WHERE task_id=OLD.id
        UNION SELECT reminder_id FROM task_waits WHERE task_id=OLD.id OR dependency_id=OLD.id);
    UPDATE task_waits SET state='cancelled',outcome='Dependency deleted'
      WHERE dependency_id=OLD.id AND state IN ('waiting','overdue');
END;

CREATE TRIGGER task_wait_change AFTER UPDATE OF assigned_agent,status,last_message_id ON bot_tasks
WHEN NEW.assigned_agent IS NOT OLD.assigned_agent OR NEW.last_message_id IS NOT OLD.last_message_id
     OR (NEW.status <> OLD.status AND NEW.status IN ('todo','completed'))
BEGIN
    UPDATE bot_messages SET state='failed',read=1,failure_reason='Board assignment changed'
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

-- 4. Migrate stored 'project:' scope prefixes to 'space:'.
UPDATE derived_records
SET memory_scope = 'space:' || substr(memory_scope, 9)
WHERE memory_scope LIKE 'project:%';

UPDATE dream_sim_entries
SET target_scope = 'space:' || substr(target_scope, 9)
WHERE target_scope LIKE 'project:%';

UPDATE dream_learning_agenda
SET target_scope = 'space:' || substr(target_scope, 9)
WHERE target_scope LIKE 'project:%';

UPDATE dream_research_briefs
SET target_scope = 'space:' || substr(target_scope, 9)
WHERE target_scope LIKE 'project:%';
