-- Keep a claimed delivery's destination, payload and retry identity immutable (ADR 0092).
CREATE UNIQUE INDEX telegram_outbox_mtproto_random_id
    ON telegram_outbox(bot_id, mtproto_random_id)
    WHERE mtproto_random_id IS NOT NULL;

CREATE TRIGGER telegram_outbox_identity_immutable
BEFORE UPDATE ON telegram_outbox
WHEN OLD.delivery_transport IS NOT NULL AND (
    NEW.id IS NOT OLD.id OR
    NEW.bot_id IS NOT OLD.bot_id OR
    NEW.chat_id IS NOT OLD.chat_id OR
    NEW.user_id IS NOT OLD.user_id OR
    NEW.update_id IS NOT OLD.update_id OR
    NEW.kind IS NOT OLD.kind OR
    NEW.chunk_index IS NOT OLD.chunk_index OR
    NEW.text IS NOT OLD.text OR
    NEW.message_thread_id IS NOT OLD.message_thread_id OR
    NEW.reply_to_message_id IS NOT OLD.reply_to_message_id OR
    NEW.is_proactive IS NOT OLD.is_proactive OR
    NEW.delivery_transport IS NOT OLD.delivery_transport OR
    NEW.mtproto_random_id IS NOT OLD.mtproto_random_id
)
BEGIN
    SELECT RAISE(ABORT, 'claimed Telegram delivery identity is immutable');
END;
