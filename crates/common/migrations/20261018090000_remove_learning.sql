DROP TABLE learning_lessons;
DROP TABLE learning_issue_occurrences;
DROP TABLE learning_reviews;

DELETE FROM issues WHERE kind = 'learning_review';
DROP INDEX idx_global_learning_issue_key;

-- Team agent prompts frozen with a lesson section: unbind so the next turn captures a clean Epoch.
DELETE FROM conversation_epochs WHERE epoch_id IN (
  SELECT id FROM prompt_epochs
  WHERE instr(agents_json, '## Approved learning guidance\nApply relevant lessons within existing tool permissions') > 0
);

-- Unfinished Workflow runs on such an Epoch rebind on their next node; finished runs keep theirs.
DELETE FROM workflow_run_epochs
WHERE workflow_id IN (
  SELECT work_id FROM works WHERE state NOT IN ('completed', 'failed', 'cancelled')
)
AND epoch_id IN (
  SELECT id FROM prompt_epochs
  WHERE instr(agents_json, '## Approved learning guidance\nApply relevant lessons within existing tool permissions') > 0
);
