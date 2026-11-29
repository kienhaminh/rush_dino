-- Guidance measurement and retirement (ADR 0035, #317).
--
-- `issue` names the recurring problem a Guidance item addresses: a dream admits at most one new
-- item per Issue per Epoch, and a retired item returns when its Issue recurs.
ALTER TABLE derived_records ADD COLUMN issue TEXT;

-- One row per Guidance item and Main turn whose Epoch carried it: Jev's judgment of whether its
-- condition applied (an opportunity) and the reply took its action (complied), whether the user
-- corrected that reply and the harm was attributed to the item (`harm`) or not (`flagged` for
-- review), and an optional hand label to calibrate Jev against. `admission_id` is the change that
-- admitted the item's wording the turn saw; an item's effect counts only its current admission.
CREATE TABLE guidance_measurements (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  admission_id TEXT,
  conversation_id TEXT NOT NULL,
  reply_message_id TEXT NOT NULL,
  epoch_id TEXT,
  request TEXT NOT NULL,
  opportunity INTEGER NOT NULL CHECK (opportunity IN (0, 1)),
  complied INTEGER NOT NULL CHECK (complied IN (0, 1)),
  harm INTEGER NOT NULL CHECK (harm IN (0, 1)),
  flagged INTEGER NOT NULL CHECK (flagged IN (0, 1)),
  correction_id TEXT,
  labeled_opportunity INTEGER CHECK (labeled_opportunity IN (0, 1)),
  labeled_complied INTEGER CHECK (labeled_complied IN (0, 1)),
  labeled_at TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (record_id, reply_message_id)
);

CREATE INDEX idx_guidance_measurements_record ON guidance_measurements(record_id, created_at);

-- The last Main reply a scope's dreams measured, by message rowid.
ALTER TABLE dream_checkpoints ADD COLUMN measured_rowid INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER dream_checkpoints_measured_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET measured_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE measured_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;
