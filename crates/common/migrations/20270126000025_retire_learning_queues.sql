-- Historic records remain available for transfer and audit. New messages and
-- tasks no longer enqueue background lesson extraction or diagnostics.
DROP TRIGGER IF EXISTS bot_experience_consume;
DROP TRIGGER IF EXISTS bot_experience_reply_insert;
DROP TRIGGER IF EXISTS bot_experience_post_insert;
DROP TRIGGER IF EXISTS bot_experience_post_update;
DROP TRIGGER IF EXISTS bot_experience_run_insert;
DROP TRIGGER IF EXISTS bot_experience_run_update;
DROP TRIGGER IF EXISTS dream_late_observation;
DROP TRIGGER IF EXISTS dream_private_source;
DROP TRIGGER IF EXISTS dream_run_settled;
DROP TRIGGER IF EXISTS dream_message_linked;
DROP TRIGGER IF EXISTS dream_request_finished;
DROP TRIGGER IF EXISTS dream_request_recorded;

-- Preserve the audit trail, but never apply uncommitted edits from the retired pipeline.
UPDATE dream_changes SET status='dropped', reason='Retired pending learning change'
WHERE status IN ('waiting','proposed') AND operation <> 'near_collision';
UPDATE derived_records SET status='dropped' WHERE status IN ('waiting','proposed')
AND NOT EXISTS (SELECT 1 FROM dream_changes WHERE operation='near_collision'
  AND (record_id=derived_records.id OR EXISTS(SELECT 1 FROM json_each(inputs_json) WHERE value=derived_records.id)));
