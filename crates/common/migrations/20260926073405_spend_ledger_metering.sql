ALTER TABLE spend_ledger ADD COLUMN metering TEXT NOT NULL DEFAULT 'usd' CHECK (metering IN ('usd', 'tokens'));
