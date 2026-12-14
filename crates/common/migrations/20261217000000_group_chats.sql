-- Keep group transcripts separate from direct chats. Each group owns its ordered
-- messages, links inbox deliveries to their triggering post and scopes Board tasks.
CREATE TABLE group_chats (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    lead TEXT NOT NULL,
    space_id TEXT REFERENCES spaces(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE group_members (
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    PRIMARY KEY (group_id, bot_id)
);

CREATE TABLE group_messages (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    parent_id TEXT REFERENCES group_messages(id),
    root_operator_id TEXT,
    request_id TEXT,
    silent INTEGER NOT NULL DEFAULT 0 CHECK (silent IN (0,1)),
    wake_message_id TEXT UNIQUE,
    created_at TEXT NOT NULL,
    UNIQUE (group_id, seq),
    UNIQUE (group_id, author, request_id)
);

CREATE TABLE group_wakes (
    message_id TEXT PRIMARY KEY REFERENCES agent_messages(id) ON DELETE CASCADE,
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    group_message_id TEXT NOT NULL REFERENCES group_messages(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    root_operator_id TEXT NOT NULL,
    cancelled INTEGER NOT NULL DEFAULT 0 CHECK (cancelled IN (0,1)),
    created_at TEXT NOT NULL
);
CREATE INDEX group_wakes_root ON group_wakes(group_id, root_operator_id);

ALTER TABLE bot_tasks ADD COLUMN origin_group_id TEXT REFERENCES group_chats(id) ON DELETE SET NULL;
CREATE INDEX bot_tasks_group ON bot_tasks(origin_group_id) WHERE origin_group_id IS NOT NULL;

CREATE INDEX group_wakes_post ON group_wakes(group_message_id);

-- Main is protected from deletion. Move leadership there and invalidate queued work
-- before removing a deleted bot's membership.
CREATE TRIGGER group_bot_deleted AFTER DELETE ON bots BEGIN
    UPDATE group_wakes SET cancelled=1 WHERE bot_id=OLD.id;
    UPDATE agent_messages SET state='failed', failure_reason='removed from group'
      WHERE state IN ('pending','processing') AND id IN
        (SELECT message_id FROM group_wakes WHERE bot_id=OLD.id);
    INSERT OR IGNORE INTO group_members(group_id,bot_id)
      SELECT id,(SELECT id FROM bots WHERE is_main=1) FROM group_chats
      WHERE lead=OLD.id AND EXISTS(SELECT 1 FROM bots WHERE is_main=1);
    UPDATE group_chats SET lead=(SELECT id FROM bots WHERE is_main=1),
      updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE lead=OLD.id;
    DELETE FROM group_members WHERE bot_id=OLD.id;
END;
