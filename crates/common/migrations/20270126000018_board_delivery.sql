-- Private to the original bot. A path is an obligation, not authority:
-- the local, revision-bound creation grant is never transferred with it.
ALTER TABLE task_handoffs ADD COLUMN agreement TEXT NOT NULL DEFAULT '[]'
    CHECK(json_type(agreement)='array');
ALTER TABLE task_handoffs ADD COLUMN delivery_path TEXT;
ALTER TABLE task_handoffs ADD COLUMN repair_draft TEXT;
