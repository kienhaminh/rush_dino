-- Add optional short position tag (`team_role`) for bots, separate from display_name and description.
ALTER TABLE bots ADD COLUMN team_role TEXT;
