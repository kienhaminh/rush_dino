ALTER TABLE bots ADD COLUMN effort TEXT
    CHECK (effort IS NULL OR effort IN ('off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'adaptive'));
ALTER TABLE bots ADD COLUMN profile_id TEXT;
