-- Bind reply and edit targets to the bot, Telegram account, chat and topic that saw them.
-- Only messages sent by the bot are eligible for edit. Do not duplicate their content.
-- Keep SQLite rowids on both receipt tables for state transfer merge and undo.
ALTER TABLE channel_messages ADD COLUMN indirect INTEGER NOT NULL DEFAULT 0;

CREATE TABLE telegram_interactive_messages (
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    receipt_id TEXT,
    PRIMARY KEY (bot_id, account_id, chat_id, thread_id, message_id)
);

CREATE TABLE telegram_inbound_messages (
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY (bot_id, account_id, chat_id, thread_id, message_id)
);
