-- Message-to-trace links so conversation message payloads can expose traceId
-- without altering the messages table.
CREATE TABLE trace_message_links (
  message_id TEXT PRIMARY KEY,
  trace_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_trace_message_links_trace ON trace_message_links(trace_id);
CREATE INDEX idx_trace_message_links_conversation ON trace_message_links(conversation_id);
