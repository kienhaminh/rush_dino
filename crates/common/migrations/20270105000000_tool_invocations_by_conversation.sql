-- A chat export (`rushdino sessions export`) reads each conversation's recorded tool calls;
-- without this index it would scan every call once per conversation.
CREATE INDEX idx_tool_invocations_conversation ON tool_invocations(conversation_id, created_at);
