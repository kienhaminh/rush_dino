-- Board goals and per-generation receipts keep follow-ups scoped and retryable across restarts.
CREATE TABLE heartbeat_settings (id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL CHECK(enabled IN (0,1)));
INSERT INTO heartbeat_settings VALUES (1,1);
CREATE TABLE heartbeat_goals (
 id TEXT PRIMARY KEY, request_key TEXT NOT NULL, chat_id TEXT NOT NULL, owner_id TEXT NOT NULL DEFAULT 'local',
 task_id TEXT NOT NULL, request TEXT NOT NULL, mode TEXT NOT NULL CHECK(mode IN ('once','until_assigned')),
 condition TEXT NOT NULL CHECK(condition IN ('unassigned','assigned')), wake_at TEXT NOT NULL, initial_wake_at TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('active','paused','cancelled','completed','waiting_input')),
 blocker TEXT, notified INTEGER NOT NULL DEFAULT 0, generation INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 UNIQUE(chat_id,request_key)
);
CREATE INDEX heartbeat_due ON heartbeat_goals(status,julianday(wake_at));
CREATE TABLE heartbeat_checks (
 goal_id TEXT NOT NULL REFERENCES heartbeat_goals(id), generation INTEGER NOT NULL,
 message_id TEXT NOT NULL UNIQUE, state TEXT NOT NULL CHECK(state IN ('queued','retry','completed','superseded','blocked')),
 attempt INTEGER NOT NULL DEFAULT 1, due_at TEXT NOT NULL, queued_at TEXT NOT NULL,
 evidence TEXT, error TEXT, observed_at TEXT, updated_at TEXT NOT NULL,
 PRIMARY KEY(goal_id,generation)
);

-- Keep the run history consistent even when a pause, hand-over, or reschedule fences a live check.
CREATE TRIGGER heartbeat_supersede_check AFTER UPDATE OF generation ON heartbeat_goals
WHEN OLD.generation <> NEW.generation BEGIN
 UPDATE heartbeat_checks SET state='superseded', updated_at=NEW.updated_at
 WHERE goal_id=OLD.id AND generation=OLD.generation AND state IN ('queued','retry');
END;
CREATE TRIGGER heartbeat_block_check AFTER UPDATE OF status ON heartbeat_goals
WHEN NEW.status='waiting_input' BEGIN
 UPDATE heartbeat_checks SET state='blocked', error=NEW.blocker, updated_at=NEW.updated_at
 WHERE goal_id=NEW.id AND generation=NEW.generation AND state IN ('queued','retry');
END;
