-- Legacy cases were all read by the Main runtime model, including peer guidance.
ALTER TABLE dream_regression_cases ADD COLUMN bot_id TEXT NOT NULL DEFAULT 'main';
UPDATE dream_regression_cases SET bot_id = '' WHERE record_id IN
  (SELECT id FROM derived_records WHERE target = 'team' OR target LIKE 'agent:%');
