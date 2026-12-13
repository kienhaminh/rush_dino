-- One-time outbound reminders belong to a specific bot, Telegram account and paired DM.
CREATE TABLE telegram_scheduled_messages (
    id TEXT PRIMARY KEY,
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    request_id TEXT NOT NULL,
    text TEXT NOT NULL,
    due_at INTEGER NOT NULL,
    due_time TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sending', 'sent', 'failed', 'cancelled')),
    error TEXT,
    platform_message_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX telegram_scheduled_due ON telegram_scheduled_messages(state, due_at);
CREATE INDEX telegram_scheduled_scope ON telegram_scheduled_messages(bot_id, account_id, chat_id, state);
