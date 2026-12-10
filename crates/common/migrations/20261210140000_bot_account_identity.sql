-- A RushDino bot account belongs to one lifetime of a bot, not to its name or
-- to any external platform account. Existing rows receive an ID exactly once.
ALTER TABLE bots ADD COLUMN account_id TEXT;

UPDATE bots SET account_id = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' ||
    substr(hex(randomblob(2)), 2) || '-' || substr('89ab', (abs(random() % 4) + 1), 1) ||
    substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)));

CREATE UNIQUE INDEX idx_bots_account_id ON bots(account_id);

-- Keep direct INSERT callers consistent with AgentManager and avoid changing
-- account identity on ordinary UPSERT updates.
CREATE TRIGGER bots_assign_account_id AFTER INSERT ON bots
WHEN NEW.account_id IS NULL
BEGIN
    UPDATE bots SET account_id = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' ||
        substr(hex(randomblob(2)), 2) || '-' || substr('89ab', (abs(random() % 4) + 1), 1) ||
        substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))) WHERE id = NEW.id;
END;
