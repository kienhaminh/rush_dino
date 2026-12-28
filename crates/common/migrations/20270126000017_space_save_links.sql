-- The device receipt is also the durable outbox. No file body or device
-- capability is copied into task history. A reset removes the source message.
ALTER TABLE space_local_jobs ADD COLUMN link_handled INTEGER NOT NULL DEFAULT 0;
-- Upgrade quietly. Only pending and future saves may wake their original chat.
UPDATE space_local_jobs SET link_handled=1 WHERE origin_run_id IS NOT NULL AND state='completed';
CREATE INDEX pending_save_links ON space_local_jobs(space_id,state,origin_run_id)
WHERE origin_run_id IS NOT NULL AND state='completed' AND link_handled=0;

CREATE INDEX task_by_coordinator_run ON tasks(coordinator_run_id)
WHERE coordinator_run_id IS NOT NULL;

-- Revising a coordinator detaches its run. Do not reinterpret the old draft
-- as an independent answer when the device comes back online.
CREATE TRIGGER retire_coordinator_links AFTER UPDATE OF coordinator_run_id ON tasks
WHEN OLD.coordinator_run_id IS NOT NULL AND NEW.coordinator_run_id IS NOT OLD.coordinator_run_id
BEGIN
    UPDATE space_local_jobs SET link_handled=1 WHERE origin_run_id=OLD.coordinator_run_id;
END;

CREATE VIEW ready_save_links AS
SELECT j.id,j.path,j.conversation,j.origin_run_id,m.rowid AS source_position
FROM space_local_jobs j
JOIN space_local_grants g ON g.space_id=j.space_id AND g.token_hash=j.grant_hash
JOIN space_local_entries e ON e.space_id=j.space_id AND e.path=j.path AND e.active=1
    AND e.local_id=j.edit_file_id AND e.modified_at=j.modified_at
JOIN runtime_runs r ON r.id=j.origin_run_id AND r.conversation_id=j.conversation
JOIN conversations c ON c.id=j.conversation
JOIN messages m ON m.id=r.id AND m.conversation_id=c.id AND m.role='user'
JOIN bots b ON b.id=j.actor
LEFT JOIN tasks t ON t.coordinator_run_id=r.id OR t.admission_run_id=r.id
WHERE j.link_handled=0 AND j.origin_run_id IS NOT NULL AND j.task_run_id IS NULL
    AND j.space_id='00000000-0000-4000-8000-000000000001'
    AND j.state='completed' AND j.kind='create' AND j.result=j.path
    AND (j.local_id GLOB 'write:*' OR j.local_id GLOB 'edit:*' OR j.local_id GLOB 'cells:*'
        OR j.local_id GLOB 'retouch:*' OR j.local_id IN ('doc','file','canvas','slides','video','song','svg_frame'))
    AND e.kind!='folder' AND e.local_id!='' AND e.modified_at!=''
    AND r.kind='assistant' AND r.state='completed' AND r.abort_requested=0
    AND r.parent_run_id IS NULL AND r.source IS NULL
    AND c.kind='user' AND c.owner_id='local' AND c.archived_at IS NULL AND c.parent_id IS NULL
    AND ((b.is_main=1 AND ((c.source='desktop' AND c.id='desktop') OR c.source='session'))
      OR (b.is_main=0 AND c.source='desktop_peer' AND c.id='desktop-peer:'||b.id
          AND EXISTS(SELECT 1 FROM bot_messages WHERE id=r.id AND from_agent='operator'
              AND to_agent=b.id AND root_chat_conversation_id=c.id)))
    AND (t.task_id IS NULL OR (t.status='done' AND t.revision=1 AND t.parent_task_id IS NULL
        AND t.assignee_bot_id=j.actor AND (t.space_id IS NULL OR t.space_id=j.space_id)
        AND json_extract(t.origin,'$.channel')='desktop'
        AND json_extract(t.origin,'$.requesterId')='local'
        AND json_extract(t.origin,'$.replyBotId')=j.actor
        AND json_extract(t.origin,'$.conversationId')=j.conversation
        AND EXISTS(SELECT 1 FROM task_deliveries d JOIN messages a ON a.id=d.delivery_id
            WHERE d.task_id=t.task_id AND d.revision=t.revision AND d.question_id IS NULL
              AND d.status='sent' AND a.conversation_id=c.id AND a.role='assistant')));
