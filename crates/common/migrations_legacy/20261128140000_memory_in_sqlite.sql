-- All Memory lives in SQLite (docs/features/memory.md, One store).
--
-- `derived_records.memory_scope` is the scope a record is recalled in: `general`, `project:<id>`
-- or `bot:<id>`. It is separate from `scope`, the dream partition every Dreamer query binds.
-- Every existing record was written install-wide, so it starts General.
ALTER TABLE derived_records ADD COLUMN memory_scope TEXT NOT NULL DEFAULT 'general';
CREATE INDEX idx_derived_records_memory_scope ON derived_records(memory_scope, kind, status);

-- The Build project a pinned mission works on, written by the server with the folder; a mission
-- without one recalls General Memory only.
ALTER TABLE mission_folders ADD COLUMN build_project_id TEXT;

-- A peer bot's seat notes, one row per save; the newest version is the live text. `source` says
-- who saved it. Undo saves an older version again, so nothing here is updated or deleted.
CREATE TABLE bot_seat_notes (
    bot_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    text TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('operator', 'dreamer', 'import', 'undo')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, version)
);

-- One row per finished inbox task of a peer bot: history the bot recalls, never edited.
-- `import_key` makes a retried import of the old `tasks.md` add each entry once.
CREATE TABLE bot_task_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    bot_id TEXT NOT NULL,
    mission_id TEXT,
    build_project_id TEXT,
    task TEXT NOT NULL,
    outcome TEXT NOT NULL,
    created_at TEXT NOT NULL,
    import_key TEXT UNIQUE
);
CREATE INDEX idx_bot_task_log_bot ON bot_task_log(bot_id, id);

-- The one-time import of the old Memory files has run: a row here means it never runs again, so a
-- file written later under `memory/` or `agents/` never becomes a record.
CREATE TABLE memory_file_import (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    imported_at TEXT NOT NULL
);
