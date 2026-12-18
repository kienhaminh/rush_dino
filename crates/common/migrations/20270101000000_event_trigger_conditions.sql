-- Event triggers gain a plain-words wake condition (wake_condition, checked by a tool-free model
-- call per event), deliveries keep a bounded copy of the event payload so a condition can be
-- tested on past events, and three delivery outcomes: skipped (condition not met), coalesced
-- (folded into a wake that had not started yet) and capped (over the hourly or daily limit).
-- SQLite cannot change a CHECK in place, so the deliveries table is rebuilt with its rows.
ALTER TABLE event_triggers ADD COLUMN wake_condition TEXT;

CREATE TABLE event_trigger_deliveries_next (
    id TEXT PRIMARY KEY,
    trigger_id TEXT NOT NULL REFERENCES event_triggers(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    dedupe_key TEXT,
    status TEXT NOT NULL CHECK (status IN ('dispatched', 'filtered', 'cooldown', 'deduped', 'blocked', 'skipped', 'coalesced', 'capped')),
    message_id TEXT,
    detail TEXT,
    payload TEXT,
    created_at TEXT NOT NULL
);

INSERT INTO event_trigger_deliveries_next
    (id, trigger_id, event_type, dedupe_key, status, message_id, detail, created_at)
SELECT id, trigger_id, event_type, dedupe_key, status, message_id, detail, created_at
FROM event_trigger_deliveries;

DROP TABLE event_trigger_deliveries;
ALTER TABLE event_trigger_deliveries_next RENAME TO event_trigger_deliveries;

CREATE INDEX idx_event_trigger_deliveries_trigger
  ON event_trigger_deliveries(trigger_id, created_at DESC);
CREATE INDEX idx_event_trigger_deliveries_dedupe
  ON event_trigger_deliveries(trigger_id, dedupe_key)
  WHERE dedupe_key IS NOT NULL;
CREATE INDEX idx_event_trigger_deliveries_message
  ON event_trigger_deliveries(message_id)
  WHERE message_id IS NOT NULL;
