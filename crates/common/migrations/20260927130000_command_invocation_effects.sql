-- The effect an invocation intends, recorded before it is applied: an
-- interrupted invocation without a result still names what it may have changed.
ALTER TABLE command_invocations ADD COLUMN effect TEXT;
