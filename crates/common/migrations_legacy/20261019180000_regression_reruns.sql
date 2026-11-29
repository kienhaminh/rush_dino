-- The comprehension regression suite reruns when the runtime model changes (ADR 0035, #317):
-- each rerun records its cases under the new model, `passed` saying whether that model still
-- predicted the expected behavior. Cases from the comprehension test itself always passed.
ALTER TABLE dream_regression_cases ADD COLUMN passed INTEGER NOT NULL DEFAULT 1 CHECK (passed IN (0, 1));
