-- Team rooms (docs/features/team.md#team-rooms): a shared room where a lead bot and the bots it
-- invites work one request through fixed steps: brief, independent analysis, up to two critique
-- rounds, the lead's decision with tasks, parallel work with cross review, and one answer.
-- Additive only: existing tables keep their rows; board tasks a room creates are ordinary
-- bot_tasks rows, linked here through team_room_tasks.
CREATE TABLE team_rooms (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    lead TEXT NOT NULL,
    -- Who the lead answers when the room is done: `operator`, `main`, or a bot id.
    requester TEXT NOT NULL DEFAULT 'operator',
    -- The inbox message the lead was answering when it opened the room, if any.
    requester_message_id TEXT,
    brief TEXT NOT NULL,
    done_criteria TEXT NOT NULL DEFAULT '',
    phase TEXT NOT NULL CHECK (phase IN ('analyze', 'debate', 'decide', 'work', 'deliver', 'closed')),
    round INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL DEFAULT 'open' CHECK (outcome IN ('open', 'delivered', 'cancelled', 'failed')),
    decision TEXT,
    -- Times the lead was reminded to decide after a decide turn ended without a decision.
    nudges INTEGER NOT NULL DEFAULT 0,
    mission_id TEXT,
    root_chat_conversation_id TEXT,
    root_run_id TEXT,
    phase_started_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    closed_at TEXT
);

CREATE INDEX idx_team_rooms_chat ON team_rooms(root_chat_conversation_id, created_at);
CREATE INDEX idx_team_rooms_phase ON team_rooms(phase);

CREATE TABLE team_room_members (
    room_id TEXT NOT NULL REFERENCES team_rooms(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('lead', 'member')),
    -- The highest post sequence this bot has been shown.
    seen_seq INTEGER NOT NULL DEFAULT 0,
    joined_at TEXT NOT NULL,
    PRIMARY KEY (room_id, bot_id)
);

CREATE INDEX idx_team_room_members_bot ON team_room_members(bot_id);

CREATE TABLE team_room_posts (
    id TEXT PRIMARY KEY,
    room_id TEXT NOT NULL REFERENCES team_rooms(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    author TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('brief', 'analysis', 'critique', 'decision', 'update', 'question', 'result', 'review', 'note', 'answer')),
    round INTEGER NOT NULL DEFAULT 0,
    task_id TEXT,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (room_id, seq)
);

-- Room facts about a board task: its key in the lead's plan, the tasks it waits for, and its review.
CREATE TABLE team_room_tasks (
    task_id TEXT PRIMARY KEY REFERENCES bot_tasks(id) ON DELETE CASCADE,
    room_id TEXT NOT NULL REFERENCES team_rooms(id) ON DELETE CASCADE,
    task_key TEXT NOT NULL,
    depends_on_json TEXT NOT NULL DEFAULT '[]',
    reviewer TEXT,
    review_state TEXT NOT NULL DEFAULT 'none' CHECK (review_state IN ('none', 'pending', 'passed', 'failed')),
    review_rounds INTEGER NOT NULL DEFAULT 0,
    -- Set once the lead has been woken about this task being blocked.
    blocked_notified INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_team_room_tasks_room ON team_room_tasks(room_id);

-- One row per inbox wake a room sent (`system:room`), so the bot's turn can be read as its step.
CREATE TABLE team_room_wakes (
    message_id TEXT PRIMARY KEY,
    room_id TEXT NOT NULL REFERENCES team_rooms(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    purpose TEXT NOT NULL CHECK (purpose IN ('analyze', 'critique', 'decide', 'work', 'review', 'replan', 'deliver')),
    round INTEGER NOT NULL DEFAULT 0,
    task_id TEXT,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'done', 'skipped', 'failed')),
    created_at TEXT NOT NULL,
    done_at TEXT
);

CREATE INDEX idx_team_room_wakes_room ON team_room_wakes(room_id, purpose, round, state);
