-- A single self-assignment can reply directly. Hold it until we know
-- whether another assignment from the same request needs a joint reply.
ALTER TABLE tasks ADD COLUMN admission_run_id TEXT;
CREATE INDEX task_admissions ON tasks(admission_run_id) WHERE admission_run_id IS NOT NULL;

CREATE VIEW runnable_tasks AS
SELECT t.* FROM task_state t
WHERE t.status='todo' AND NOT EXISTS (
    SELECT 1 FROM runtime_runs r WHERE r.id=t.admission_run_id
    AND r.state NOT IN ('completed','failed','aborted')
);

-- A coordinated worker can ask before the rest of the team has finished.
-- Expose the question and its reply address together only after review.
CREATE VIEW operator_task_questions AS
SELECT t.task_id,t.question_id,t.origin,coalesce(d.text,t.waiting_reason) AS question
FROM tasks t LEFT JOIN task_deliveries d ON d.task_id=t.task_id
    AND d.revision=t.revision AND d.question_id=t.question_id
WHERE t.status='waiting' AND t.question_id IS NOT NULL
    AND (d.delivery_id IS NOT NULL OR NOT EXISTS(
        SELECT 1 FROM task_team m WHERE m.task_id=t.task_id
    ));

CREATE VIEW operator_task_state AS
SELECT t.task_id,t.origin,objective_key,created_by,created_at,title,files,goal,
       assignee_bot_id,execution_conversation_id,revision,status,parent_task_id,
       space_id,due_at,wake_at,scheduled_waits,
       CASE WHEN t.question_id IS NULL THEN waiting_reason ELSE q.question END AS waiting_reason,
       q.question_id,answer,result,delivery_status,run_id,coordinator_run_id
FROM task_state t LEFT JOIN operator_task_questions q ON q.task_id=t.task_id;
