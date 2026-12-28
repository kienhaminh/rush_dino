-- The app merges duties and normalizes names in db::bot_profiles before this
-- change. Preserve duties even for a standalone SQLx upgrade or a fresh baseline.
UPDATE bots
SET system_prompt = rtrim(system_prompt) || char(10, 10) || '## Responsibilities' || char(10, 10) || rules
WHERE trim(rules) <> '';

ALTER TABLE bots DROP COLUMN rules;
