-- A mission pinned to one folder: every turn on that mission uses the folder as its workspace and
-- writes only there, temp and package caches (docs/features/safety.md, Write fence). Written by the
-- server when an operator-registered Build project starts a session; never by a request.
CREATE TABLE mission_folders (
    mission_id TEXT PRIMARY KEY NOT NULL,
    folder TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
