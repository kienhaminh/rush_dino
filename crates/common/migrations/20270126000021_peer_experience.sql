-- Peer Home now completes assistant runs. Preserve inbox receipts for older exchanges.
DROP VIEW bot_experience_unprocessed_signals;
CREATE VIEW bot_experience_unprocessed_signals AS
WITH signals AS (
    SELECT * FROM bot_experience_signals
    UNION ALL
    SELECT 'run', r.id, b.id, 'office', r.id, 'run:' || r.id
    FROM runtime_runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN bots b ON c.id='desktop-peer:' || b.id AND b.is_main=0
    WHERE c.kind='user' AND c.source='desktop_peer' AND c.owner_id='local' AND c.parent_id IS NULL
      AND r.kind='assistant' AND r.state='completed' AND r.source IS NULL AND r.parent_run_id IS NULL
      AND r.input_text NOT LIKE '[Started by agent %' AND julianday(r.created_at)>=julianday(b.created_at)
)
SELECT s.* FROM signals s
WHERE NOT EXISTS (SELECT 1 FROM bot_experience_processed p
                  WHERE p.bot_id=s.bot_id AND p.request_id=s.request_id);

INSERT OR IGNORE INTO bot_experience_queue(bot_id,source_kind,source_id,request_id)
SELECT s.bot_id,s.source_kind,s.source_id,s.request_id FROM bot_experience_unprocessed_signals s
JOIN bots b ON b.id=s.bot_id AND b.is_main=0 WHERE s.source_kind='office';
