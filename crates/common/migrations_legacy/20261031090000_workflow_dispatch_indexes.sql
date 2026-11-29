-- Indexes for the workflow dispatcher's idle checks: live works by state and deadline, and
-- settled-state events awaiting delivery. The dispatcher reads these every tick before it
-- takes the write lock, so an idle server no longer scans works or work_events.
CREATE INDEX idx_works_state_deadline ON works(state, deadline_at);
CREATE INDEX idx_work_events_type ON work_events(event_type, work_id, cursor);
