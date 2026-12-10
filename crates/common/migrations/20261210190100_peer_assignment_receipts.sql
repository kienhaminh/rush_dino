-- Retain operator assignment receipts so an acknowledged turn can be retried safely.
CREATE TABLE peer_assignment_receipts (
    request_id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    message TEXT NOT NULL,
    assignment_id TEXT NOT NULL,
    agent_name TEXT NOT NULL,
    conversation_id TEXT NOT NULL
);
