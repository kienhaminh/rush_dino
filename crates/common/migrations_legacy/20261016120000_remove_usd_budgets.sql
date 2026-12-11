-- Remove the per-Task and per-Workflow USD budgets (ADR 0031, superseding ADR 0030).
-- Priced calls stay metered in spend_ledger; only the daily caps still deny.
ALTER TABLE tasks DROP COLUMN budget_usd;

DROP TRIGGER works_admission_immutable;

UPDATE works
SET budget_limits_json = json_remove(budget_limits_json, '$.max_cost_usd')
WHERE json_valid(budget_limits_json) AND json_type(budget_limits_json, '$.max_cost_usd') IS NOT NULL;

CREATE TRIGGER works_admission_immutable
BEFORE UPDATE OF command_id, request, objective, criteria_json, conversation_id,
  admission_json, budget_limits_json
ON works
BEGIN
  SELECT RAISE(ABORT, 'work admission snapshot is immutable');
END;
