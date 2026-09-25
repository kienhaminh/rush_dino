-- External channels and the mobile gateway are gone. Their transcripts stay
-- readable; only transport credentials and pairing state are dropped.
DROP TABLE IF EXISTS channel_pairing_approvals;
DROP TABLE IF EXISTS channel_pairing_requests;
DROP TABLE IF EXISTS mobile_gateway_api_keys;

-- The seeded mobile conversation has no history on most installs.
DELETE FROM conversations
WHERE id = 'mobile'
  AND NOT EXISTS (SELECT 1 FROM messages WHERE conversation_id = 'mobile')
  AND NOT EXISTS (SELECT 1 FROM orchestration_works WHERE conversation_id = 'mobile');
