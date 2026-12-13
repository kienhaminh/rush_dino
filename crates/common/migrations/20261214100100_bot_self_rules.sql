-- Bot-authored working rules are separate from operator-authored bot rules.
CREATE TABLE bot_self_rules (
    bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
