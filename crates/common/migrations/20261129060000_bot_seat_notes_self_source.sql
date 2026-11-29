-- Allow bots to save their own seat notes via the `memory` self-management tool (`source = 'self'`).
CREATE TABLE bot_seat_notes_next (
    bot_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    text TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('operator', 'dreamer', 'import', 'undo', 'self')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, version)
);

INSERT INTO bot_seat_notes_next (bot_id, version, text, source, created_at)
SELECT bot_id, version, text, source, created_at FROM bot_seat_notes;

DROP TABLE bot_seat_notes;
ALTER TABLE bot_seat_notes_next RENAME TO bot_seat_notes;
