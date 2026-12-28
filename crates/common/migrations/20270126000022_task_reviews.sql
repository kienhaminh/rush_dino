-- A submission is a non-runnable wait. Keep tasks.result reserved for
-- accepted results so existing consumers cannot read an unapproved draft.
ALTER TABLE tasks ADD COLUMN review_mode TEXT NOT NULL DEFAULT 'auto'
    CHECK(review_mode IN ('auto','bot','user'));
CREATE TABLE task_reviews (
    task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    result TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('auto','bot','user')),
    reviewer_bot_id TEXT,
    submitted_at INTEGER NOT NULL DEFAULT (unixepoch()),
    approved_at INTEGER,
    feedback TEXT,
    claimed_until INTEGER,
    PRIMARY KEY(task_id,revision),
    CHECK((mode='bot')=(reviewer_bot_id IS NOT NULL)),
    CHECK(approved_at IS NULL OR feedback IS NULL)
);
CREATE INDEX review_deadlines ON task_reviews(claimed_until) WHERE claimed_until IS NOT NULL;
CREATE TRIGGER retire_task_review AFTER UPDATE OF revision ON tasks
WHEN NEW.revision<>OLD.revision BEGIN
    UPDATE task_reviews SET claimed_until=NULL WHERE task_id=OLD.task_id AND revision=OLD.revision;
END;

DROP VIEW operator_task_state;
DROP VIEW task_state;
CREATE VIEW task_state AS
SELECT t.task_id,t.source_key,t.objective_key,t.origin,t.created_by,t.assignee_bot_id,
       t.execution_conversation_id,t.goal,t.space_id,t.due_at,t.parent_task_id,t.parent_revision,
       t.depth,t.revision,t.run_id,t.lease_token,t.lease_expires_at,t.wake_at,t.waiting_reason,
       t.waiting_inputs,t.question_id,t.answer,t.created_at,t.scheduled_waits,t.joined_children,
       t.title,t.files,t.coordinator_run_id,t.pause_question,t.admission_run_id,t.acceptance,
       CASE WHEN r.task_id IS NOT NULL THEN 'in_review' ELSE t.status END AS status,
       coalesce(r.result,t.result) AS result, t.review_mode,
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
SELECT t.task_id,t.origin,objective_key,created_by,created_at,title,files,goal,
       assignee_bot_id,execution_conversation_id,revision,status,parent_task_id,
       space_id,due_at,wake_at,scheduled_waits,depends_on,reference_ids,acceptance,blocked,
       CASE WHEN t.question_id IS NULL THEN waiting_reason ELSE q.question END AS waiting_reason,
       q.question_id,answer,result,delivery_status,run_id,coordinator_run_id,review_mode,reviewer_bot_id,reviews
FROM task_state t LEFT JOIN operator_task_questions q ON q.task_id=t.task_id;
