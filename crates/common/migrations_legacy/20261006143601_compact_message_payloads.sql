-- Presentation that is exactly derivable from content need not store the text again.
ALTER TABLE messages ADD COLUMN rich_content_encoding TEXT NOT NULL DEFAULT 'json'
  CHECK (rich_content_encoding IN ('json', 'plain_text', 'markdown', 'blocks'));

WITH documents AS MATERIALIZED (
  SELECT rowid, content,
    CASE WHEN json_valid(rich_content) THEN rich_content ELSE '{}' END AS doc
  FROM messages WHERE rich_content IS NOT NULL
), payloads AS MATERIALIZED (
  SELECT rowid,
    CASE WHEN json_array_length(doc, '$.blocks') = 1
      AND json_extract(doc, '$.blocks[0].type') = 'formatted_text'
      AND json_type(doc, '$.blocks[0].text') = 'text'
      AND json_extract(doc, '$.blocks[0].text') = content
      AND json_extract(doc, '$.blocks[0].format') IN ('plain_text', 'markdown')
      AND (SELECT count(*) FROM json_each(doc, '$.blocks[0]')) = 3
      THEN json_extract(doc, '$.blocks[0].format') ELSE 'blocks' END AS encoding,
    coalesce(json_extract(doc, '$.blocks'), '[]') AS blocks
  FROM documents
  WHERE json_type(doc) = 'object'
    AND json_type(doc, '$.fallbackText') = 'text'
    AND json_extract(doc, '$.fallbackText') = content
    AND (json_type(doc, '$.blocks') IS NULL OR json_type(doc, '$.blocks') = 'array')
    AND (SELECT count(*) FROM json_each(doc)) =
      CASE WHEN json_type(doc, '$.blocks') IS NULL THEN 1 ELSE 2 END
    AND NOT EXISTS (SELECT 1 FROM json_each(doc) WHERE key NOT IN ('fallbackText', 'blocks'))
)
UPDATE messages
SET rich_content_encoding = (SELECT encoding FROM payloads WHERE payloads.rowid = messages.rowid),
    rich_content = (SELECT CASE WHEN encoding IN ('plain_text', 'markdown') THEN NULL ELSE blocks END
                    FROM payloads WHERE payloads.rowid = messages.rowid)
WHERE rowid IN (SELECT rowid FROM payloads);
