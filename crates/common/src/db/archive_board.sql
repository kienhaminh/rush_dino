-- Copy every record before dropping any parent. Old triggers must not run on teardown.
DROP TRIGGER task_operator_question;
DROP TRIGGER task_operator_reply;
DROP TRIGGER count_deleted_completion;
DROP TRIGGER task_confirmation_reset;
DROP TRIGGER task_unarchive;
INSERT INTO board_history SELECT 'bot_task_confirmations', rowid, json_object(
    'task_id', task_id,
    'review_token', review_token,
    'confirmed_by', confirmed_by,
    'confirmed_at', confirmed_at
) FROM bot_task_confirmations;
INSERT INTO board_history SELECT 'bot_task_notes', rowid, json_object(
    'id', id,
    'task_id', task_id,
    'author', author,
    'body', body,
    'created_at', created_at,
    'seen_at', seen_at,
    'kind', kind,
    'reply_to_note_id', reply_to_note_id,
    'mentions_json', mentions_json
) FROM bot_task_notes;
INSERT INTO board_history SELECT 'task_evidence', rowid, json_object(
    'task_id', task_id,
    'summary', summary,
    'urls_json', urls_json,
    'merged_json', merged_json,
    'verification_pending', verification_pending,
    'checked', checked,
    'recorded_at', recorded_at
) FROM task_evidence;
INSERT INTO board_history SELECT 'document_reviews', rowid, json_object(
    'id', id,
    'space_id', space_id,
    'path', path,
    'revision', revision,
    'task_id', task_id,
    'requested_by', requested_by,
    'reviewer', reviewer,
    'status', status,
    'comment', comment,
    'created_at', created_at,
    'decided_at', decided_at
) FROM document_reviews;
INSERT INTO board_history SELECT 'board_grants', rowid, json_object(
    'id', id,
    'delegate', delegate,
    'board', board,
    'scope', scope,
    'expires_at', expires_at,
    'created_at', created_at,
    'revoked_at', revoked_at
) FROM board_grants;
INSERT INTO board_history SELECT 'deleted_task_counts', rowid, json_object(
    'created_day', created_day,
    'completed', completed
) FROM deleted_task_counts;
INSERT INTO board_history SELECT 'task_retention_policy', rowid, json_object(
    'id', id,
    'archive_days', archive_days,
    'trim_days', trim_days,
    'delete_days', delete_days
) FROM task_retention_policy;
INSERT INTO board_history SELECT 'bot_tasks', rowid, json_object(
    'id', id,
    'title', title,
    'description', description,
    'priority', priority,
    'assigned_agent', assigned_agent,
    'position', position,
    'last_message_id', last_message_id,
    'expected_proof', expected_proof,
    'labels_json', labels_json,
    'created_by', created_by,
    'created_at', created_at,
    'updated_at', updated_at,
    'completed_at', completed_at,
    'check_asked_at', check_asked_at,
    'origin_channel_id', origin_channel_id,
    'parent_id', parent_id,
    'areas_json', areas_json,
    'origin_group_id', origin_group_id,
    'status', status,
    'archived_at', archived_at,
    'keep', keep
) FROM bot_tasks;
DROP TABLE bot_task_confirmations;
DROP TABLE bot_task_notes;
DROP TABLE task_evidence;
DROP TABLE document_reviews;
DROP TABLE board_grants;
DROP TABLE deleted_task_counts;
DROP TABLE task_retention_policy;
DROP TABLE bot_tasks;

-- Keep the previous assignment settings for audit, without restoring a reporting hierarchy.
INSERT INTO board_history SELECT 'bot_assignment_settings', rowid, json_object(
    'id', id, 'claim_tags', claim_tags, 'reports_to', reports_to,
    'autopull_paused', autopull_paused, 'autopull_streak', autopull_streak
) FROM bots;
ALTER TABLE bots DROP COLUMN claim_tags;
ALTER TABLE bots DROP COLUMN reports_to;
ALTER TABLE bots DROP COLUMN autopull_paused;
ALTER TABLE bots DROP COLUMN autopull_streak;
