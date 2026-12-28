-- The session identifies one inbound message across run recovery attempts.
CREATE TABLE telegram_dm_replies (
    session_id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL UNIQUE,
    conversation_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id INTEGER,
    message_id TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','failed','claimed','sent','suppressed','abandoned')),
    UNIQUE(conversation_id,message_id)
);
CREATE INDEX telegram_dm_pending ON telegram_dm_replies(bot_id,state);
