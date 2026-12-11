-- Telegram receives only opaque choice tokens. Keep the choice data with the
-- exact bot account, destination, and delivered message that issued the card.
CREATE TABLE telegram_cards (
    id TEXT PRIMARY KEY NOT NULL,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id TEXT NOT NULL,
    outbound_id TEXT UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
    message_id TEXT,
    prompt TEXT NOT NULL,
    markup TEXT NOT NULL,
    choices TEXT NOT NULL
);

