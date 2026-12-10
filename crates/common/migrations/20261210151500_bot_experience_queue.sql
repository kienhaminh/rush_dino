-- Queue references to completed exchanges. The durable source rows retain all dialogue.
-- Completing a receipt removes every signal for it in the same transaction as its lesson.
CREATE TABLE bot_experience_queue (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    source_kind TEXT NOT NULL,
    source_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY (source_kind, source_id, bot_id)
);
CREATE INDEX idx_bot_experience_queue_receipt ON bot_experience_queue(bot_id, request_id);

-- This view identifies completion signals by primary key. Eligibility and audience are
-- rechecked against the actual source before a dream uses an exchange.
CREATE VIEW bot_experience_signals AS
SELECT 'run' AS event_kind, r.id AS event_id, b.id AS bot_id, 'office' AS source_kind,
       r.id AS source_id, 'run:' || r.id AS request_id
FROM runtime_runs r JOIN conversations c ON c.id=r.conversation_id JOIN bots b ON b.id='main'
WHERE r.kind='assistant' AND r.state='completed' AND r.source IS NULL AND r.parent_run_id IS NULL
  AND c.kind='user' AND c.source IN ('desktop','session','telegram_dm')
  AND r.input_text NOT LIKE '[Started by agent %' AND julianday(r.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'reply', a.id, b.id, 'private_inbox', q.id, 'inbox:' || q.id
FROM agent_messages a JOIN agent_messages q ON q.id=a.reply_to_message_id
JOIN bots b ON b.id=a.from_agent AND b.id=q.to_agent
WHERE a.kind='deliverable' AND a.to_agent='operator' AND q.from_agent='operator'
  AND q.kind='request' AND julianday(q.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'post', o.id, b.id, 'channel_inbox', q.id, 'inbox:' || q.id
FROM channel_messages o JOIN agent_messages a ON a.id=substr(o.source_ref,15)
JOIN agent_messages q ON q.id=a.reply_to_message_id JOIN bots b ON b.id=q.to_agent
WHERE o.direction='out' AND o.state='sent' AND o.source_ref GLOB 'agent_message:*'
  AND a.from_agent=b.id AND o.bot_id=b.id AND julianday(q.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'post', o.id, b.id, 'channel_run', n.run_id,
       COALESCE('inbox:' || t.agent_message_id, 'run:' || n.run_id)
FROM channel_messages o JOIN user_notifications n ON n.id=substr(o.source_ref,14)
JOIN channel_turn_runs tr ON tr.run_id=n.run_id JOIN bots b ON b.id='main'
LEFT JOIN channel_message_turns t ON t.inbound_id=tr.inbound_id AND t.bot_id=b.id
WHERE o.direction='out' AND o.state='sent' AND o.source_ref GLOB 'notification:*'
  AND o.bot_id=b.id AND julianday(o.created_at)>=julianday(b.created_at);

CREATE VIEW bot_experience_unprocessed_signals AS
SELECT s.* FROM bot_experience_signals s
WHERE NOT EXISTS (SELECT 1 FROM bot_experience_processed p
                  WHERE p.bot_id=s.bot_id AND p.request_id=s.request_id);

INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals;

CREATE TRIGGER bot_experience_consume AFTER INSERT ON bot_experience_processed BEGIN
    DELETE FROM bot_experience_queue WHERE bot_id=NEW.bot_id AND request_id=NEW.request_id;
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

CREATE TRIGGER bot_experience_reply_insert AFTER INSERT ON agent_messages
WHEN NEW.kind='deliverable' AND NEW.to_agent='operator'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='reply' AND event_id=NEW.id;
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
