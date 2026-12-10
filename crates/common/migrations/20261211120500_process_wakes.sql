-- Persist process launch and exit evidence until a reader observes it or the owning bot is notified.
CREATE TABLE process_wakes (
    process_id TEXT PRIMARY KEY,
    event_json TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'observed', 'delivered')),
    created_at TEXT NOT NULL
);
CREATE INDEX process_wakes_pending ON process_wakes(state, created_at);
CREATE TABLE process_launches (
    process_id TEXT PRIMARY KEY,
    boot_id TEXT NOT NULL,
    event_json TEXT NOT NULL,
    suppress_wake INTEGER NOT NULL DEFAULT 0
);
