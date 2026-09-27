-- Session executions keep piped stdin open under one session ID. Input
-- counters track what the Supervisor acknowledged.
ALTER TABLE command_executions ADD COLUMN mode TEXT NOT NULL DEFAULT 'oneshot' CHECK (mode IN ('oneshot', 'session'));
ALTER TABLE command_executions ADD COLUMN session_id TEXT;
ALTER TABLE command_executions ADD COLUMN input_sequence INTEGER NOT NULL DEFAULT 0;
ALTER TABLE command_executions ADD COLUMN input_bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE command_executions ADD COLUMN input_closed INTEGER NOT NULL DEFAULT 0 CHECK (input_closed IN (0, 1));
