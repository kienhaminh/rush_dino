-- How recovery settled a host call its script left pending when the host went
-- away: from its own receipt, as interrupted without one, or never admitted.
ALTER TABLE command_script_calls ADD COLUMN recovered TEXT;
