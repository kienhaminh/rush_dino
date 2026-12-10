-- Existing instructions belong to the team. Personal ownership is a bot identifier.
ALTER TABLE pinned_instructions ADD COLUMN scope_owner TEXT NOT NULL DEFAULT '';
ALTER TABLE pinned_instructions ADD COLUMN operator_message_id TEXT;
ALTER TABLE pinned_instructions ADD COLUMN source_bot_id TEXT;
ALTER TABLE pinned_instructions ADD COLUMN scoped_dedupe_key TEXT;
CREATE UNIQUE INDEX idx_pinned_instructions_scoped_dedupe ON pinned_instructions(scoped_dedupe_key);
DROP INDEX idx_pinned_instructions_active_key;
CREATE UNIQUE INDEX idx_pinned_instructions_active_key
  ON pinned_instructions(subject, attribute, scope_owner)
  WHERE superseded_by IS NULL AND removed_at IS NULL;
CREATE INDEX idx_personal_pin_source ON pinned_instructions(operator_message_id)
  WHERE scope_owner <> '' AND operator_message_id IS NOT NULL;

-- A pin can be saved after an observation was gathered. Enforce its audience
-- when reading evidence as well. Peer inbox transcripts prefix the receipt ID.
CREATE VIEW shareable_observations AS
WITH private_messages(id) AS (
    SELECT operator_message_id FROM pinned_instructions
      WHERE scope_owner <> '' AND operator_message_id IS NOT NULL
    UNION ALL
    SELECT 'inbox-user:' || operator_message_id FROM pinned_instructions
      WHERE scope_owner <> '' AND operator_message_id IS NOT NULL
)
SELECT o.* FROM observations o
WHERE NOT EXISTS (SELECT 1 FROM private_messages)
   OR (
     COALESCE(json_extract(o.evidence_json, '$.userMessageId'), '') NOT IN private_messages
     AND COALESCE(json_extract(o.evidence_json, '$.messageId'), '') NOT IN private_messages
     AND (
       EXISTS (
         SELECT 1 FROM json_each(o.evidence_json, '$.derivedFrom')
         WHERE value = 'private-pin-context-redacted'
       )
       OR COALESCE((
         SELECT prior.id FROM messages reply JOIN messages prior
           ON prior.conversation_id = reply.conversation_id AND prior.rowid < reply.rowid
         WHERE reply.id = json_extract(o.evidence_json, '$.messageId') AND prior.role = 'user'
         ORDER BY prior.rowid DESC LIMIT 1
       ), '') NOT IN private_messages
     )
   );
