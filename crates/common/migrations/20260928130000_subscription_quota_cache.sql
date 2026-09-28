CREATE TABLE subscription_quota_cache (
    profile_id TEXT PRIMARY KEY,
    fingerprint TEXT NOT NULL,
    attempted_at INTEGER NOT NULL,
    observed_at TEXT,
    snapshot TEXT,
    last_error TEXT
);
