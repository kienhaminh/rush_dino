-- Add optional Space association (`space_id`) and Space Lead flag (`is_space_lead`) to SQLite `bots`
-- so bundled Space starter bots and custom operator bots can attach to a Space as normal editable rows.
-- Rules: docs/features/spaces.md#default-bots-space-lead-skills-and-screens, docs/features/team.md#definitions-rules-and-sessions
ALTER TABLE bots ADD COLUMN space_id TEXT;
ALTER TABLE bots ADD COLUMN is_space_lead INTEGER NOT NULL DEFAULT 0;
