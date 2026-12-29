-- Recreate only the differences from the 0.2 baseline for the upgrade tests.
DROP TABLE installed_plugins;
ALTER TABLE bots DROP COLUMN team_role;
ALTER TABLE bots ADD COLUMN claim_tags TEXT;
ALTER TABLE bots ADD COLUMN reports_to TEXT;
ALTER TABLE bots ADD COLUMN autopull_paused INTEGER NOT NULL DEFAULT 0;
ALTER TABLE bots ADD COLUMN autopull_streak INTEGER NOT NULL DEFAULT 0;

CREATE TABLE board_grants (
    id TEXT PRIMARY KEY,
    delegate TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    board TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    scope TEXT NOT NULL CHECK (scope IN ('read', 'edit')),
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);

CREATE TABLE bot_task_confirmations (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    review_token TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    confirmed_by TEXT,
    confirmed_at TEXT,
    CHECK ((confirmed_by IS NULL) = (confirmed_at IS NULL))
);

CREATE TABLE bot_task_notes (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    seen_at TEXT
, kind TEXT NOT NULL DEFAULT 'comment', reply_to_note_id TEXT, mentions_json TEXT);

CREATE TABLE bot_tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'urgent')),
    assigned_agent TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    last_message_id TEXT,
    expected_proof TEXT,
    labels_json TEXT NOT NULL DEFAULT '[]',
    created_by TEXT NOT NULL DEFAULT 'operator',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT,
    check_asked_at TEXT,
    origin_channel_id TEXT REFERENCES channels(id) ON DELETE SET NULL,
    parent_id TEXT REFERENCES bot_tasks(id) ON DELETE SET NULL,
    areas_json TEXT NOT NULL DEFAULT '[]'
, origin_group_id TEXT REFERENCES group_chats(id) ON DELETE SET NULL, status TEXT NOT NULL DEFAULT 'todo'
    CHECK (status IN ('todo', 'in_progress', 'needs_you', 'completed')), archived_at TEXT, keep INTEGER NOT NULL DEFAULT 0 CHECK (keep IN (0,1)));

CREATE TABLE deleted_task_counts (
    created_day TEXT PRIMARY KEY NOT NULL,
    completed INTEGER NOT NULL
);

CREATE TABLE document_reviews (
    id TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    requested_by TEXT NOT NULL,
    reviewer TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','changes_requested')),
    comment TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT,
    FOREIGN KEY(space_id,path,revision) REFERENCES policy_revisions(space_id,path,revision)
);

CREATE TABLE task_evidence (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    summary TEXT,
    urls_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(urls_json)),
    merged_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(merged_json)),
    verification_pending INTEGER NOT NULL DEFAULT 0,
    checked TEXT,
    recorded_at TEXT NOT NULL
);

CREATE TABLE task_retention_policy (
    id INTEGER PRIMARY KEY CHECK(id=1),
    archive_days INTEGER NOT NULL CHECK(archive_days > 0),
    trim_days INTEGER NOT NULL CHECK(trim_days > archive_days),
    delete_days INTEGER NOT NULL CHECK(delete_days > trim_days)
);

CREATE INDEX board_grants_delegate ON board_grants(delegate, expires_at) WHERE revoked_at IS NULL;

CREATE INDEX idx_bot_task_notes_task ON bot_task_notes(task_id, created_at);

CREATE INDEX bot_tasks_group ON bot_tasks(origin_group_id) WHERE origin_group_id IS NOT NULL;

CREATE INDEX idx_bot_tasks_agent ON bot_tasks(assigned_agent, status);

CREATE INDEX idx_bot_tasks_message
    ON bot_tasks(last_message_id);

CREATE INDEX idx_bot_tasks_origin_channel
    ON bot_tasks(origin_channel_id, created_at)
    WHERE origin_channel_id IS NOT NULL;

CREATE INDEX idx_bot_tasks_pos_updated
  ON bot_tasks(position ASC, updated_at DESC);

CREATE INDEX idx_bot_tasks_status_pos ON bot_tasks(status, position ASC, updated_at DESC);

CREATE INDEX document_reviews_path ON document_reviews(space_id,path,created_at);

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

CREATE TRIGGER count_deleted_completion AFTER DELETE ON bot_tasks
WHEN OLD.status='completed'
BEGIN
    INSERT INTO deleted_task_counts(created_day,completed)
    VALUES (coalesce(date(OLD.created_at),''),1)
    ON CONFLICT(created_day) DO UPDATE SET completed=completed+1;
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

CREATE TRIGGER task_unarchive AFTER UPDATE OF status ON bot_tasks
WHEN NEW.status <> 'completed' AND NEW.archived_at IS NOT NULL
BEGIN
    UPDATE bot_tasks SET archived_at=NULL WHERE id=NEW.id;
END;
