-- Bound continuation attempts and keep reviewed proposals immutable.
ALTER TABLE tasks ADD COLUMN scheduled_waits INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tasks ADD COLUMN joined_children INTEGER NOT NULL DEFAULT 0;

UPDATE tasks SET scheduled_waits=1 WHERE wake_at IS NOT NULL;
UPDATE tasks SET joined_children=(
    SELECT count(*) FROM tasks c
    WHERE c.parent_task_id=tasks.task_id AND c.parent_revision=tasks.revision
) WHERE waiting_children=1;

-- The operator's decision is bound to one immutable profile and origin.
CREATE TRIGGER bot_proposals_immutable
BEFORE UPDATE OF proposal_id,scope_key,chat_id,actor_id,source_message_id,profile ON bot_proposals
BEGIN
    SELECT RAISE(ABORT,'Changed profile or origin requires a new proposal');
END;
