-- Stores peer bot definitions and self-declared rules in SQLite instead of
-- filesystem .md/.toml templates. Enforces docs/features/team.md.
CREATE TABLE IF NOT EXISTS bots (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    system_prompt TEXT NOT NULL DEFAULT '',
    rules TEXT,
    icon TEXT,
    tools TEXT,
    skills TEXT,
    color TEXT,
    model TEXT,
    model_tier TEXT,
    inbox_enabled INTEGER NOT NULL DEFAULT 1,
    claim_tags TEXT,
    temperament TEXT,
    owns TEXT,
    anti_jobs TEXT,
    oversight TEXT,
    proof_requirements TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
