-- What the bots may use in a channel's turns (docs/features/channels.md#channel-turns).
-- Every channel, existing ones too, starts restricted; the operator gives a channel full tools.
ALTER TABLE channels ADD COLUMN tools TEXT NOT NULL DEFAULT 'restricted'
    CHECK (tools IN ('restricted', 'full'));
