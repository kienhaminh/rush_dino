-- A retired mission keeps the folder it was pinned to, so a project a removed in-place Build
-- Session could write waits for the operator's review before the server runs git there again
-- (docs/features/spaces.md, Build Space). Rows retired before this migration kept no folder.
ALTER TABLE mission_folders ADD COLUMN retired_folder TEXT;
ALTER TABLE mission_folders ADD COLUMN retired_at TEXT;

-- Folders the operator reviewed; a mission retired over a folder after its review needs a new one.
CREATE TABLE reviewed_folders (
    folder TEXT PRIMARY KEY NOT NULL,
    reviewed_at TEXT NOT NULL
);
