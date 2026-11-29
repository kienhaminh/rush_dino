-- Stores per-bot Telegram connection metadata, one-time pairing state, and
-- polling cursor (`last_update_id`) without storing bot tokens in SQLite.
-- Enforces docs/features/web-app.md.
CREATE TABLE IF NOT EXISTS bot_telegram_connections (
    agent_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    bot_username TEXT,
    bot_display_name TEXT,
    allowed_chat_id INTEGER,
    allowed_username TEXT,
    pairing_code TEXT,
    pairing_expires_at TEXT,
    last_update_id INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'disconnected'
        CHECK (state IN ('disconnected', 'pairing', 'connected', 'error')),
    last_error TEXT,
    last_connected_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
