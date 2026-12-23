-- What a device job asks of its file besides the path, as JSON: which lines to read, or the size of
-- the window a page is looked at in. Never the file's own text.
ALTER TABLE space_local_jobs ADD COLUMN request TEXT NOT NULL DEFAULT '';
