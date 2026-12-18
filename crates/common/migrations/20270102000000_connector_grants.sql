-- sandbox_grants also keeps connector actions a bot may run without asking again: kind
-- 'connector', value = the registered tool name `<server>__<tool>`, granted by the operator with
-- "Always allow" on a connector approval card and removed under Settings › Sandbox. A grant only
-- replaces the operator's question; the action reviewer still checks every call.
-- SQLite cannot change a CHECK in place, so the table is rebuilt with its rows.
CREATE TABLE sandbox_grants_next (
    bot_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('path', 'host', 'connector')),
    value TEXT NOT NULL,
    granted_by TEXT NOT NULL CHECK (granted_by IN ('reviewer', 'operator', 'learned')),
    reason TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    PRIMARY KEY (bot_id, kind, value)
);

INSERT INTO sandbox_grants_next (bot_id, kind, value, granted_by, reason, created_at, last_used_at)
SELECT bot_id, kind, value, granted_by, reason, created_at, last_used_at FROM sandbox_grants;

DROP TABLE sandbox_grants;

ALTER TABLE sandbox_grants_next RENAME TO sandbox_grants;
