-- Proactive delivery log for zero-distraction Attention Guard (dedup, quiet hours, rate cap).

CREATE TABLE proactive_deliveries (
    id TEXT PRIMARY KEY,
    destination TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('routine', 'goal', 'follow_up')),
    source_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    body TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('delivered', 'deferred', 'suppressed_dedup', 'suppressed_rate')),
    deliver_after TEXT,
    created_at TEXT NOT NULL,
    delivered_at TEXT
);

CREATE INDEX idx_proactive_deliveries_dedup
    ON proactive_deliveries(destination, source_id, content_hash, created_at);
CREATE INDEX idx_proactive_deliveries_rate
    ON proactive_deliveries(destination, state, delivered_at);
CREATE INDEX idx_proactive_deliveries_deferred
    ON proactive_deliveries(state, deliver_after)
    WHERE state = 'deferred';
