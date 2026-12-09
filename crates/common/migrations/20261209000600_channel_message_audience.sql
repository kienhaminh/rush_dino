-- Freeze whether later copies of an inbound message may reach other Telegram accounts.
ALTER TABLE channel_messages ADD COLUMN per_account_turns INTEGER NOT NULL DEFAULT 0
    CHECK (per_account_turns IN (0, 1));
