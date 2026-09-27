-- The trace and parent span an agent tool call ran under, when the caller
-- carried one; other invocations derive theirs from the task's run.
ALTER TABLE command_invocations ADD COLUMN trace_id TEXT;
ALTER TABLE command_invocations ADD COLUMN parent_span_id TEXT;
