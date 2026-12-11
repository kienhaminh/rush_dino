-- Bind existing Bot API deliveries and persist MTProto retry identity (ADR 0090).
ALTER TABLE telegram_outbox ADD COLUMN delivery_transport TEXT CHECK (delivery_transport IS NULL OR delivery_transport IN ('bot_api','mtproto'));
ALTER TABLE telegram_outbox ADD COLUMN mtproto_random_id INTEGER CHECK (mtproto_random_id IS NULL OR mtproto_random_id <> 0);
UPDATE telegram_outbox SET delivery_transport='bot_api';
