-- A delegated request has one coordinating reply bot. Its initial chat turn
-- must finish admitting siblings before the coordinator sees any result.
ALTER TABLE tasks ADD COLUMN coordinator_run_id TEXT;
ALTER TABLE tasks ADD COLUMN pause_question INTEGER NOT NULL DEFAULT 0;

-- A coordinated update may discuss other assignments. Resume a worker
-- with its own original question only, even if answered before delivery.
ALTER TABLE task_answers ADD COLUMN question TEXT;
ALTER TABLE task_answers ADD COLUMN task_revision INTEGER;
UPDATE task_answers SET (question,task_revision)=(
    SELECT d.text,d.revision FROM task_deliveries d
    WHERE d.task_id=task_answers.task_id AND d.question_id=task_answers.question_id
);

CREATE INDEX task_coordinators ON tasks(status, coordinator_run_id)
    WHERE coordinator_run_id IS NOT NULL;

-- Only the current revisions belong to a request. A nested question can
-- block it just as a direct assignment can.
CREATE VIEW task_team AS
WITH RECURSIVE members(root_id, task_id, revision) AS (
    SELECT p.task_id,c.task_id,c.revision FROM tasks p
    JOIN tasks c ON c.parent_task_id=p.task_id AND c.parent_revision=p.revision
    WHERE p.coordinator_run_id IS NOT NULL AND p.status IN ('waiting','todo','in_progress')
    UNION ALL
    SELECT p.root_id,c.task_id,c.revision FROM members p
    JOIN tasks c ON c.parent_task_id=p.task_id AND c.parent_revision=p.revision
)
SELECT m.root_id,t.task_id,t.status,
       t.status='waiting' AND t.waiting_children=0 AND t.wake_at IS NULL AS blocked,
       t.delivery_status IS NOT NULL AS notified
FROM members m JOIN task_state t ON m.task_id=t.task_id;

-- Coalesce simultaneous blockers. One addressed question remains open at
-- a time. A timer by itself never consumes a coordinator turn.
CREATE VIEW task_coordinator_ready AS
SELECT root_id FROM task_team
GROUP BY root_id
HAVING min(status='done')
    OR (max(blocked) AND NOT max(status IN ('todo','in_progress','cancelled'))
                     AND NOT max(blocked AND notified));
