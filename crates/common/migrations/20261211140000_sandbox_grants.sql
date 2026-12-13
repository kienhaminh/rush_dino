-- What the sandbox lets each bot do beyond its turn's folders and the hosts every bot reaches
-- (sandbox plan GĐ2): folders its commands may write and hosts they may reach. A grant comes from
-- the boundary reviewer or the operator when a bot asked to widen its sandbox, or was learned
-- while the egress proxy only recorded. The operator sees and removes them
-- (`rushdino security grants`).
CREATE TABLE sandbox_grants (
    bot_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('path', 'host')),
    value TEXT NOT NULL,
    granted_by TEXT NOT NULL CHECK (granted_by IN ('reviewer', 'operator', 'learned')),
    reason TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    PRIMARY KEY (bot_id, kind, value)
);

-- The hosts bots reached while the proxy only recorded are the allowlist it learned; private
-- and denylisted hosts stay blocked whatever was recorded.
INSERT OR IGNORE INTO sandbox_grants (bot_id, kind, value, granted_by, reason, created_at)
SELECT bot_id, 'host', host, 'learned', 'reached while the egress proxy only recorded',
       MIN(first_at)
FROM egress_hosts
WHERE verdict = 'new'
GROUP BY bot_id, host;
