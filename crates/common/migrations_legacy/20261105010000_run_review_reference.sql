-- Persist the admission-time, reference-only conversation window for direct review.
ALTER TABLE runtime_runs ADD COLUMN review_reference_json TEXT;
