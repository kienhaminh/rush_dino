-- Desktops that sign requests with their own Ed25519 key (docs/features/operations.md#remote-hosting-and-pairing).
-- The server keeps only public keys; revoking a device keeps its row so the list shows it.
CREATE TABLE operator_devices (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    public_key TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER,
    revoked_at INTEGER
);

-- One-time connect codes, kept only as the SHA-256 of their token. `expires_at` is NULL for the
-- setup code a container gets from RUSHDINO_SETUP_CODE, which lives until it is used.
CREATE TABLE operator_connect_codes (
    token_hash TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('cli', 'desktop', 'setup')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER,
    used_at INTEGER,
    device_id TEXT REFERENCES operator_devices(id)
);
