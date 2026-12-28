-- Pin evidence, never a device capability. The live job and grant must still
-- exist at review and delivery, even after restart or state transfer.
ALTER TABLE task_handoffs ADD COLUMN source_receipts TEXT CHECK(json_type(source_receipts)='array');

CREATE VIEW task_source_drafts AS
SELECT t.task_id,t.revision,e.path,e.modified_at,
       json_array(j.id,e.path,e.local_id,e.modified_at) AS receipt
FROM tasks t JOIN space_local_jobs j ON j.origin_run_id=t.coordinator_run_id
JOIN space_local_grants g ON g.space_id=j.space_id AND g.token_hash=j.grant_hash
JOIN space_local_entries e ON e.space_id=j.space_id AND e.path=j.result
    AND e.local_id=j.edit_file_id AND e.modified_at=j.modified_at
WHERE j.actor=t.assignee_bot_id AND j.actor=json_extract(t.origin,'$.replyBotId')
    AND j.conversation=json_extract(t.origin,'$.conversationId')
    AND json_extract(t.origin,'$.channel')='desktop' AND json_extract(t.origin,'$.requesterId')='local'
    AND j.space_id='00000000-0000-4000-8000-000000000001'
    AND (t.space_id IS NULL OR t.space_id=j.space_id)
    AND j.task_run_id IS NULL AND j.kind='create' AND j.local_id LIKE 'write:%'
    AND j.state='completed' AND j.result=j.path AND e.active=1 AND e.kind!='folder'
    AND e.local_id!='' AND e.modified_at!='';
