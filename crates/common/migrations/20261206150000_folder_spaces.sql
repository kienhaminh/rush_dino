-- Folder Spaces replace the installable Space packages (Build, Research, Office, Design).
-- A Space is a named local folder holding files of many kinds. A file the operator opens gets one
-- row in space_files with its own conversation and mission (pinned to the Space folder), so the
-- operator and bots share one team chat per file. Files stay on disk; rows are only an index.
-- Data in the old package tables is copied into these tables once at startup
-- (crates/server/src/spaces/legacy.rs), because those tables exist only where a package was
-- installed. office_pages is kept as it is, by the operator's decision.
CREATE TABLE spaces (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE space_files (
    id TEXT PRIMARY KEY NOT NULL,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE (space_id, path)
);

CREATE INDEX space_files_conversation_idx ON space_files (conversation_id);

-- What the bots made for a Space: a file in it (path), a link (url), or, for work imported from
-- Build Sessions and Research experiments, the chat it happened in (conversation_id only).
CREATE TABLE space_results (
    id TEXT PRIMARY KEY NOT NULL,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    path TEXT,
    url TEXT,
    summary TEXT NOT NULL DEFAULT '',
    bot_id TEXT,
    conversation_id TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX space_results_space_idx ON space_results (space_id, created_at);
CREATE INDEX space_results_conversation_idx ON space_results (conversation_id);

-- Who last wrote each path through RushDino: a bot id, or 'operator'.
CREATE TABLE space_edits (
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    editor TEXT NOT NULL,
    edited_at TEXT NOT NULL,
    PRIMARY KEY (space_id, path)
);

-- Which old package tables were already copied in, so each is imported once and a Space the
-- operator removes is not brought back.
CREATE TABLE space_legacy_imports (
    source TEXT PRIMARY KEY NOT NULL,
    imported_at TEXT NOT NULL
);

-- Memory recall is scoped by Space instead of Build project; legacy.rs maps old project ids.
ALTER TABLE mission_folders RENAME COLUMN build_project_id TO space_id;
ALTER TABLE bot_task_log RENAME COLUMN build_project_id TO space_id;

-- Bots no longer belong to a Space package: every bot is a normal bot.
ALTER TABLE bots DROP COLUMN is_space_lead;
ALTER TABLE bots DROP COLUMN space_id;

-- The package ledger: nothing installs or switches Spaces any more.
DROP INDEX space_objects_by_space;
DROP TABLE space_objects;
DROP TABLE space_migrations;
