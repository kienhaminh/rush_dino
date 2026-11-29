-- Add exact-action and background-operation correlation to the review audit (ADR 0087).
-- Earlier audit rows remain historical evidence, never reusable execution grants.
ALTER TABLE shell_reviews ADD COLUMN operation_id TEXT;
ALTER TABLE shell_reviews ADD COLUMN action_digest TEXT;
CREATE INDEX shell_reviews_operation ON shell_reviews(operation_id, created_at);
