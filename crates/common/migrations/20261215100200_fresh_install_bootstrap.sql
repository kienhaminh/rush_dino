-- Fresh-install bootstrap state for Main's static English welcome bubble and opening-turn handoff.
CREATE TABLE fresh_install_bootstrap (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    state TEXT NOT NULL CHECK (state IN ('pending', 'completed')),
    turns_used INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

-- Existing installs that already have messages, extra conversations, or peer bots skip bootstrap.
INSERT OR IGNORE INTO fresh_install_bootstrap (singleton, state, turns_used, updated_at)
SELECT 1, 'completed', 0, datetime('now')
WHERE EXISTS (SELECT 1 FROM messages LIMIT 1)
   OR EXISTS (SELECT 1 FROM conversations WHERE id <> 'desktop' LIMIT 1)
   OR EXISTS (SELECT 1 FROM bots WHERE id <> 'main' LIMIT 1);
