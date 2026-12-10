-- Keep all historical deliveries, including duplicates from before atomic admission.
CREATE TABLE event_trigger_receipts (
    trigger_id TEXT NOT NULL REFERENCES event_triggers(id) ON DELETE CASCADE,
    dedupe_key TEXT NOT NULL,
    delivery_id TEXT NOT NULL,
    PRIMARY KEY (trigger_id, dedupe_key)
);
INSERT INTO event_trigger_receipts (trigger_id, dedupe_key, delivery_id)
SELECT trigger_id, dedupe_key, MIN(id) FROM event_trigger_deliveries
WHERE status = 'dispatched' AND dedupe_key IS NOT NULL
GROUP BY trigger_id, dedupe_key;
CREATE TABLE agent_loop_occurrences (
    loop_id TEXT NOT NULL REFERENCES agent_loops(id) ON DELETE CASCADE,
    due_at TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY (loop_id, due_at)
);
CREATE TABLE peer_inbox_runs (
    message_id TEXT PRIMARY KEY REFERENCES agent_messages(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL
);
