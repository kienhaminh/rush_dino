-- Grouping remains independent of prerequisites. The consumer owns its edges
-- for one revision. A producer can be reassigned without losing consumers.
-- SQLite cannot rewrite column references made indirectly via task_state.*.
DROP VIEW operator_task_state;
DROP VIEW operator_task_questions;
DROP VIEW task_coordinator_ready;
DROP VIEW task_team;
ALTER TABLE tasks ADD COLUMN acceptance TEXT;
ALTER TABLE tasks RENAME COLUMN waiting_children TO waiting_inputs;

CREATE TABLE task_briefs (
    task_id TEXT NOT NULL REFERENCES tasks(task_id),
    revision INTEGER NOT NULL,
    goal TEXT NOT NULL,
    acceptance TEXT,
    PRIMARY KEY(task_id,revision)
);
INSERT INTO task_briefs SELECT task_id,revision,goal,acceptance FROM tasks;
CREATE TRIGGER task_brief_created AFTER INSERT ON tasks BEGIN
    INSERT INTO task_briefs VALUES(NEW.task_id,NEW.revision,NEW.goal,NEW.acceptance);
END;
CREATE TRIGGER task_brief_changed AFTER UPDATE OF revision ON tasks
WHEN NEW.revision<>OLD.revision AND NEW.status<>'cancelled' BEGIN
    INSERT INTO task_briefs VALUES(NEW.task_id,NEW.revision,NEW.goal,NEW.acceptance);
END;

CREATE TABLE task_dependencies (
    task_id TEXT NOT NULL REFERENCES tasks(task_id),
    revision INTEGER NOT NULL,
    input_id TEXT NOT NULL REFERENCES tasks(task_id),
    required INTEGER NOT NULL CHECK(required IN (0,1)),
    PRIMARY KEY(task_id,revision,input_id),
    CHECK(task_id<>input_id)
);
CREATE INDEX task_consumers ON task_dependencies(input_id,task_id) WHERE required=1;
INSERT INTO task_dependencies
SELECT p.task_id,p.revision,c.task_id,1 FROM tasks p
JOIN tasks c ON c.parent_task_id=p.task_id AND c.parent_revision=p.revision
WHERE p.waiting_inputs=1 OR p.coordinator_run_id IS NOT NULL;

DROP VIEW task_state;
CREATE VIEW task_unmet AS
SELECT e.task_id,e.revision,e.input_id,
       i.status IN ('cancelled','done') AS failed
FROM task_dependencies e JOIN tasks i ON i.task_id=e.input_id
WHERE e.required=1 AND (i.status<>'done' OR length(trim(i.result))=0);

CREATE VIEW task_state AS
SELECT t.*,
       (SELECT json_group_array(input_id) FROM task_dependencies e
         WHERE e.task_id=t.task_id AND e.revision=t.revision AND e.required=1) AS depends_on,
       (SELECT json_group_array(input_id) FROM task_dependencies e
         WHERE e.task_id=t.task_id AND e.revision=t.revision AND e.required=0) AS reference_ids,
       t.status='waiting' AND t.wake_at IS NULL AND (t.waiting_inputs=0 OR EXISTS(
         SELECT 1 FROM task_unmet u WHERE u.task_id=t.task_id AND u.revision=t.revision AND u.failed)) AS blocked,
       (SELECT d.status FROM task_deliveries d WHERE d.task_id=t.task_id
         AND d.revision=t.revision AND d.question_id IS t.question_id) AS delivery_status
FROM tasks t;

-- Walk only required outputs. UNION deduplicates a shared diamond input.
CREATE VIEW task_team AS
WITH RECURSIVE members(root_id, task_id) AS (
    SELECT p.task_id,e.input_id FROM tasks p JOIN task_dependencies e
      ON e.task_id=p.task_id AND e.revision=p.revision AND e.required=1
    WHERE p.coordinator_run_id IS NOT NULL AND p.status IN ('waiting','todo','in_progress')
    UNION
    SELECT m.root_id,e.input_id FROM members m JOIN tasks t ON t.task_id=m.task_id
    JOIN task_dependencies e ON e.task_id=t.task_id AND e.revision=t.revision AND e.required=1
)
SELECT m.root_id,t.task_id,t.status,
       t.status='waiting' AND t.waiting_inputs=0 AND t.wake_at IS NULL AS blocked,
       t.delivery_status IS NOT NULL AS notified
FROM members m JOIN task_state t ON m.task_id=t.task_id;
CREATE VIEW task_coordinator_ready AS
SELECT root_id FROM task_team
GROUP BY root_id
HAVING (min(status='done') AND NOT EXISTS (
    SELECT 1 FROM task_unmet u JOIN tasks r ON r.task_id=u.task_id AND r.revision=u.revision
    WHERE r.task_id=root_id))
    OR (max(blocked) AND NOT max(status IN ('todo','in_progress'))
                     AND NOT max(blocked AND notified));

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
       space_id,due_at,wake_at,scheduled_waits,depends_on,reference_ids,acceptance,blocked,
       CASE WHEN t.question_id IS NULL THEN waiting_reason ELSE q.question END AS waiting_reason,
       q.question_id,answer,result,delivery_status,run_id,coordinator_run_id
FROM task_state t LEFT JOIN operator_task_questions q ON q.task_id=t.task_id;
