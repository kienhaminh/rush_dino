-- References to general notes seen by the submitting worker. Never copy note bodies.
ALTER TABLE task_reviews ADD COLUMN shared_evidence TEXT;
