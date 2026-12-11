-- Where content written outside the workspace (web pages, connector data, outside chats) had
-- reached the sender's run before it sent the message: a JSON list of tool names, or NULL. The
-- receiving bot is told, and its own run carries the list on.
ALTER TABLE agent_messages ADD COLUMN outside_sources_json TEXT;
