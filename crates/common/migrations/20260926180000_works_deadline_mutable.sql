-- A Plan's deadline moves forward by the time it spends paused.
DROP TRIGGER works_admission_immutable;
CREATE TRIGGER works_admission_immutable
BEFORE UPDATE OF command_id, request, objective, criteria_json, conversation_id,
  admission_json, budget_limits_json
ON works
BEGIN
  SELECT RAISE(ABORT, 'work admission snapshot is immutable');
END;
