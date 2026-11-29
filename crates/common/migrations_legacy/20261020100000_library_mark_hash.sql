-- A Library mark lapses once its document changes (ADR 0035, #319): `hash` is the SHA-256 of the
-- document's text the dream judged. Marks written before it have none and stand until undone.
ALTER TABLE library_marks ADD COLUMN hash TEXT;
