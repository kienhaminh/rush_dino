-- Optional lifetime USD budget for a Task's priced provider calls (ADR 0030).
ALTER TABLE tasks ADD COLUMN budget_usd REAL CHECK (budget_usd IS NULL OR budget_usd > 0);
