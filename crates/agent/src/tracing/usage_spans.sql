-- Usage only. Trust a recorded ID first. A call may inherit from its direct
-- parent, never from a sibling or the last bot active in the same conversation.
SELECT s.*, COALESCE(NULLIF(s.agent_id, ''), CASE
    WHEN s.kind = 'llm_call' AND s.attributes_json IS NOT NULL AND
        CASE WHEN json_valid(s.attributes_json) THEN
            json_extract(s.attributes_json, '$.purpose') IN ('dreaming', 'heartbeat', 'compaction', 'delegation')
        ELSE 1 END THEN NULL
    WHEN s.kind IN ('request', 'llm_call', 'tool_call') THEN (
        SELECT COALESCE(NULLIF(p.agent_id, ''), CASE
            -- Legacy Main turns used the request span and assistant run
            -- without stamping an agent. Require exactly one matching run.
            WHEN p.name = 'request' AND r.kind = 'assistant' AND r.conversation_id = p.conversation_id
                 AND (r.source IS NULL OR r.source IN ('recovery', 'routine'))
                 AND p.conversation_id <> '' AND p.conversation_id NOT GLOB 'inbox-*'
                 AND json_extract(p.attributes_json, '$.messageId') IS NULL THEN (SELECT id FROM bots WHERE is_main=1)
            -- Older inbox runs may have an unrelated runtime trace ID.
            -- Match the actual receipt, recipient and queue instead.
            WHEN (p.name = 'inbox: ' || a.to_agent OR p.name = 'inbox: ' || (SELECT slug FROM bots WHERE id=a.to_agent))
                 AND (r.id IS NULL OR (r.kind = 'assistant' AND r.conversation_id = p.conversation_id
                     AND (r.source = 'agent:' || a.to_agent OR (a.loop_id IS NOT NULL AND r.source = 'routine'))))
                 AND ((a.loop_id IS NOT NULL AND p.conversation_id = 'routine:' || a.id)
                     OR (a.loop_id IS NULL AND (a.queue_key = a.to_agent
                         OR instr(a.queue_key, a.to_agent || '@') = 1)
                         AND p.conversation_id = 'inbox-' || replace(lower(a.to_agent), ' ', '-')
                             || substr(a.queue_key, length(a.to_agent) + 1)))
                 THEN a.to_agent
        END)
        FROM trace_spans p
        LEFT JOIN runtime_runs r ON r.trace_id = p.trace_id
        LEFT JOIN agent_messages a ON a.id = CASE WHEN json_valid(p.attributes_json)
            THEN json_extract(p.attributes_json, '$.messageId') END
        WHERE p.span_id = CASE WHEN s.kind = 'request' THEN s.span_id ELSE s.parent_span_id END
          AND p.trace_id = s.trace_id
          AND (s.conversation_id IS NULL OR p.conversation_id IS NULL OR s.conversation_id = p.conversation_id)
          AND ((p.kind = 'agent_run' AND COALESCE(p.agent_id, '') <> '')
               OR (p.kind = 'request' AND p.parent_span_id IS NULL))
          AND CASE WHEN p.attributes_json IS NULL THEN 1 WHEN json_valid(p.attributes_json)
                   THEN json_extract(p.attributes_json, '$.purpose') IS NULL ELSE 0 END
        GROUP BY p.span_id HAVING count(*) = 1
    )
END, '') AS usage_agent_id
FROM trace_spans s
