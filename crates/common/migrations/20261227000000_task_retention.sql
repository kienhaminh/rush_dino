ALTER TABLE bot_tasks ADD COLUMN archived_at TEXT;
ALTER TABLE bot_tasks ADD COLUMN keep INTEGER NOT NULL DEFAULT 0 CHECK (keep IN (0,1));

-- Previously unconfirmed cards could be retained indefinitely. An upgrade must
-- not erase their history or implicitly opt them into destructive cleanup.
UPDATE bot_tasks SET keep=1 WHERE status='completed';

CREATE TRIGGER task_unarchive AFTER UPDATE OF status ON bot_tasks
WHEN NEW.status <> 'completed' AND NEW.archived_at IS NOT NULL
BEGIN
    UPDATE bot_tasks SET archived_at=NULL WHERE id=NEW.id;
END;

CREATE TABLE task_retention_policy (
    id INTEGER PRIMARY KEY CHECK(id=1),
    archive_days INTEGER NOT NULL CHECK(archive_days > 0),
    trim_days INTEGER NOT NULL CHECK(trim_days > archive_days),
    delete_days INTEGER NOT NULL CHECK(delete_days > trim_days)
);
INSERT INTO task_retention_policy VALUES (1,7,90,180);

-- Board range filters use creation dates. Store just one count per UTC day,
-- including operator deletions, atomically with the removal of the card.
CREATE TABLE deleted_task_counts (
    created_day TEXT PRIMARY KEY NOT NULL,
    completed INTEGER NOT NULL
);
CREATE TRIGGER count_deleted_completion AFTER DELETE ON bot_tasks
WHEN OLD.status='completed'
BEGIN
    INSERT INTO deleted_task_counts(created_day,completed)
    VALUES (coalesce(date(OLD.created_at),''),1)
    ON CONFLICT(created_day) DO UPDATE SET completed=completed+1;
END;
