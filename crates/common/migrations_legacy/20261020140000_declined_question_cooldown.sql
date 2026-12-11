-- A question to Main the user declined (`unanswered`) may reach the user again once
-- `dreaming.declined_question_hours` passed (#320): only a question waiting for the user
-- (`escalated`) keeps another escalation of it in its scope out.
DROP INDEX idx_main_questions_escalated;

CREATE UNIQUE INDEX idx_main_questions_escalated
  ON main_questions(IFNULL(project_id, ''), question_key)
  WHERE status = 'escalated';
