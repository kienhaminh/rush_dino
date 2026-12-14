-- Grant a delegate time-limited read or edit access to one bot's board, with explicit revocation.
CREATE TABLE board_grants (
    id TEXT PRIMARY KEY,
    delegate TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    board TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    scope TEXT NOT NULL CHECK (scope IN ('read', 'edit')),
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX board_grants_delegate ON board_grants(delegate, expires_at) WHERE revoked_at IS NULL;
