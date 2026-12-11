-- Source privacy outlives the pin: a state merge may discard a conflicting pin.
-- Inbox transcript IDs wrap the receipt ID, so store the canonical receipt once.
CREATE TABLE private_instruction_sources (
    message_id TEXT PRIMARY KEY NOT NULL
);
INSERT OR IGNORE INTO private_instruction_sources(message_id)
SELECT CASE WHEN operator_message_id GLOB 'inbox-user:*'
            THEN substr(operator_message_id, 12) ELSE operator_message_id END
FROM pinned_instructions
WHERE scope_owner <> '' AND operator_message_id IS NOT NULL;

CREATE TRIGGER private_instruction_source_insert AFTER INSERT ON pinned_instructions
WHEN NEW.scope_owner <> '' AND NEW.operator_message_id IS NOT NULL
BEGIN
    INSERT OR IGNORE INTO private_instruction_sources(message_id)
    VALUES (CASE WHEN NEW.operator_message_id GLOB 'inbox-user:*'
                 THEN substr(NEW.operator_message_id, 12) ELSE NEW.operator_message_id END);
END;
CREATE TRIGGER private_instruction_source_update AFTER UPDATE OF scope_owner, operator_message_id ON pinned_instructions
WHEN NEW.scope_owner <> '' AND NEW.operator_message_id IS NOT NULL
BEGIN
    INSERT OR IGNORE INTO private_instruction_sources(message_id)
    VALUES (CASE WHEN NEW.operator_message_id GLOB 'inbox-user:*'
                 THEN substr(NEW.operator_message_id, 12) ELSE NEW.operator_message_id END);
END;

DROP VIEW shareable_observations;
CREATE VIEW shareable_observations AS
WITH private_messages(id) AS (
    SELECT message_id FROM private_instruction_sources
    UNION ALL
    SELECT 'inbox-user:' || message_id FROM private_instruction_sources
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
