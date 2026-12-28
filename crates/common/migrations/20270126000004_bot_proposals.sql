-- Each immutable proposal ID identifies one exact profile. A changed scope
-- requires a fresh proposal and a new operator decision.
CREATE TABLE bot_proposals (
    proposal_id TEXT PRIMARY KEY NOT NULL,
    scope_key TEXT NOT NULL,
    chat_id TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    source_message_id TEXT NOT NULL,
    profile TEXT NOT NULL CHECK (json_valid(profile)),
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','rejected','creating','created','failed')),
    decision_message_id TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(chat_id,decision_message_id),
    UNIQUE(chat_id,source_message_id,scope_key)
);
CREATE UNIQUE INDEX bot_proposals_active ON bot_proposals(scope_key) WHERE state IN ('pending','creating');
