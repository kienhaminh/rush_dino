-- Retain consumed slots even after inbox cleanup, membership removal or Stop.
CREATE TABLE group_mention_grants (
    mention_chain_id TEXT NOT NULL,
    source_message_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    group_id TEXT NOT NULL,
    coordinator INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (mention_chain_id, source_message_id, bot_id)
);
INSERT OR IGNORE INTO group_mention_grants
SELECT w.root_operator_id,w.group_message_id,w.bot_id,w.group_id,
       w.rowid = MIN(w.rowid) OVER (PARTITION BY w.root_operator_id)
FROM group_wakes w;

CREATE TABLE group_mention_stops (
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    mention_chain_id TEXT NOT NULL,
    PRIMARY KEY (group_id, mention_chain_id)
);
CREATE TABLE group_mention_notices (
    mention_chain_id TEXT PRIMARY KEY,
    reason TEXT NOT NULL
);
ALTER TABLE bot_messages ADD COLUMN group_attempt TEXT;
ALTER TABLE peer_inbox_runs ADD COLUMN group_attempt TEXT;
CREATE INDEX peer_inbox_runs_by_run ON peer_inbox_runs(run_id);
UPDATE bot_messages SET group_attempt=id WHERE state='processing' AND id IN (SELECT message_id FROM group_wakes);
UPDATE peer_inbox_runs SET group_attempt=message_id WHERE message_id IN (SELECT message_id FROM group_wakes);
CREATE VIEW active_group_wakes AS
SELECT w.*,r.run_id
FROM group_wakes w
JOIN group_members m ON m.group_id=w.group_id AND m.bot_id=w.bot_id
JOIN bot_messages a ON a.id=w.message_id AND a.state='processing'
JOIN peer_inbox_runs r ON r.message_id=w.message_id AND r.group_attempt=a.group_attempt
WHERE w.cancelled=0 AND NOT EXISTS (
    SELECT 1 FROM group_mention_stops s
    WHERE s.group_id=w.group_id AND s.mention_chain_id=w.root_operator_id
);
