-- The assignment and its receipt commit together. A claimed send is never
-- retried after an uncertain network result.
CREATE TABLE telegram_card_replies (
    assignment_id TEXT PRIMARY KEY REFERENCES agent_messages(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'claimed', 'sent', 'suppressed', 'abandoned'))
);
CREATE INDEX telegram_card_replies_pending ON telegram_card_replies(bot_id, account_id, state);

-- A later pairing, even to the same chat, cannot resurrect an old response.
CREATE TRIGGER telegram_card_reply_unpaired AFTER UPDATE OF allowed_chat_id, enabled ON bot_telegram_connections
WHEN NEW.enabled = 0 OR NEW.allowed_chat_id IS NOT OLD.allowed_chat_id
BEGIN
    UPDATE telegram_card_replies SET state='abandoned' WHERE bot_id=OLD.agent_id AND state='pending';
END;
CREATE TRIGGER telegram_card_reply_disconnect AFTER DELETE ON bot_telegram_connections
BEGIN
    UPDATE telegram_card_replies SET state='abandoned' WHERE bot_id=OLD.agent_id AND state='pending';
END;
