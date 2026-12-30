-- Existing work remains executable. Tracking items share the Board and revision
-- history but cannot take a lease, wait for inputs or produce a worker result.
ALTER TABLE tasks ADD COLUMN mode TEXT NOT NULL DEFAULT 'execution'
    CHECK(mode='execution' OR (mode='tracking' AND parent_task_id IS NULL
      AND status IN ('todo','done','cancelled') AND wake_at IS NULL
      AND admission_run_id IS NULL AND coordinator_run_id IS NULL
      AND assignee_bot_id=created_by AND files='[]'));

DROP VIEW runnable_tasks;
DROP VIEW operator_task_state;
DROP VIEW task_state;
CREATE VIEW task_state AS
SELECT t.task_id,t.mode,t.source_key,t.objective_key,t.origin,t.created_by,t.assignee_bot_id,
       t.execution_conversation_id,t.goal,t.space_id,t.due_at,t.parent_task_id,t.parent_revision,
       t.depth,t.revision,t.run_id,t.lease_token,t.lease_expires_at,t.wake_at,t.waiting_reason,
       t.waiting_inputs,t.question_id,t.answer,t.created_at,t.scheduled_waits,t.joined_children,
       t.title,t.files,t.coordinator_run_id,t.pause_question,t.admission_run_id,t.acceptance,
       CASE WHEN r.task_id IS NOT NULL THEN 'in_review' ELSE t.status END AS status,
       CASE WHEN t.mode='execution' THEN coalesce(r.result,t.result) END AS result, t.review_mode,
       CASE WHEN t.review_mode='bot' THEN t.created_by END AS reviewer_bot_id,
       (SELECT json_group_array(json_object('revision',v.revision,'result',v.result,
          'feedback',v.feedback,'approvedAt',v.approved_at,'submittedAt',v.submitted_at,
          'mode',v.mode,'reviewerBotId',v.reviewer_bot_id) ORDER BY v.revision)
          FROM task_reviews v WHERE v.task_id=t.task_id) AS reviews,
       (SELECT json_group_array(input_id) FROM task_dependencies e
         WHERE e.task_id=t.task_id AND e.revision=t.revision AND e.required=1) AS depends_on,
       (SELECT json_group_array(input_id) FROM task_dependencies e
         WHERE e.task_id=t.task_id AND e.revision=t.revision AND e.required=0) AS reference_ids,
       t.status='waiting' AND r.task_id IS NULL AND t.wake_at IS NULL AND (t.waiting_inputs=0 OR EXISTS(
         SELECT 1 FROM task_unmet u WHERE u.task_id=t.task_id AND u.revision=t.revision AND u.failed)) AS blocked,
       (SELECT d.status FROM task_deliveries d WHERE d.task_id=t.task_id
         AND d.revision=t.revision AND d.question_id IS t.question_id) AS delivery_status
FROM tasks t LEFT JOIN task_reviews r ON r.task_id=t.task_id AND r.revision=t.revision AND t.status='waiting';

CREATE VIEW operator_task_state AS
SELECT t.task_id,t.mode,t.origin,objective_key,created_by,created_at,title,files,goal,
       assignee_bot_id,execution_conversation_id,revision,status,parent_task_id,
       space_id,due_at,wake_at,scheduled_waits,depends_on,reference_ids,acceptance,blocked,
       CASE WHEN t.question_id IS NULL THEN waiting_reason ELSE q.question END AS waiting_reason,
       q.question_id,answer,result,delivery_status,run_id,coordinator_run_id,review_mode,reviewer_bot_id,reviews
FROM task_state t LEFT JOIN operator_task_questions q ON q.task_id=t.task_id;

CREATE VIEW runnable_tasks AS
SELECT t.* FROM task_state t
WHERE t.mode='execution' AND t.status='todo' AND NOT EXISTS (
    SELECT 1 FROM runtime_runs r WHERE r.id=t.admission_run_id
    AND r.state NOT IN ('completed','failed','aborted')
);
