ALTER TABLE spend_ledger ADD COLUMN project_id TEXT;
CREATE INDEX idx_spend_ledger_day_project ON spend_ledger(day, project_id);
