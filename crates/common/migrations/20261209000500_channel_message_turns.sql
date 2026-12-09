-- A shared Telegram message can start one inbox turn per speaking bot.
CREATE TABLE channel_message_turns (
    inbound_id TEXT NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    agent_message_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY (inbound_id, bot_id)
);
