-- The security log: an append-only record of control-plane changes (configuration, credentials,
-- skills, bot definitions, channel roles) and of the network hosts bots reach. Each row carries
-- the hash of the row before it, so a changed or removed row breaks the chain
-- (`rushdino security verify`). Rows are never updated; each server keeps its own log and a
-- state bundle carries none of it.
CREATE TABLE security_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    actor_kind TEXT NOT NULL CHECK (actor_kind IN ('operator', 'bot', 'system')),
    actor_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    subject TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT '{}',
    prev_hash TEXT NOT NULL,
    hash TEXT NOT NULL UNIQUE
);
CREATE INDEX idx_security_log_kind ON security_log(kind, seq);

CREATE TRIGGER security_log_append_only
BEFORE UPDATE ON security_log
BEGIN
    SELECT RAISE(ABORT, 'security_log rows are never changed');
END;

-- The last fingerprint the control-plane watch saw of each source, so a change made while the
-- server was down is still noticed at the next start.
CREATE TABLE security_watch_state (
    source TEXT PRIMARY KEY,
    fingerprint TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Hosts bot shells reached through the egress proxy, one row per bot, host and port, with the
-- verdict the sandbox would give the host (known, new, denylisted, private).
CREATE TABLE egress_hosts (
    bot_id TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    verdict TEXT NOT NULL CHECK (verdict IN ('known', 'new', 'denylisted', 'private')),
    connections INTEGER NOT NULL DEFAULT 0,
    first_at TEXT NOT NULL,
    last_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, host, port)
);
CREATE INDEX idx_egress_hosts_last ON egress_hosts(last_at);
