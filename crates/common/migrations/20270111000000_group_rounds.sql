-- What a group does with one message. The bots whose role it touches speak one at a time, each
-- takes its own part, parts run on their own, and the lead closes a round several bots worked on.
-- A round's id is the post that opened it (group_wakes.root_operator_id).
CREATE TABLE group_rounds (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'open'
        CHECK (state IN ('open', 'pausing', 'paused', 'stopped', 'done')),
    -- Bot turns since the newest message from the operator.
    turns INTEGER NOT NULL DEFAULT 0,
    -- The newest message the round answers.
    post_id TEXT REFERENCES group_messages(id) ON DELETE SET NULL,
    -- The newest message nobody has been picked for yet.
    hearing_id TEXT REFERENCES group_messages(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX group_rounds_live ON group_rounds(group_id)
    WHERE state IN ('open', 'pausing', 'paused');
CREATE INDEX group_rounds_hearing ON group_rounds(hearing_id) WHERE hearing_id IS NOT NULL;

-- Bots still to speak, best fit first.
CREATE TABLE group_speakers (
    round_id TEXT NOT NULL REFERENCES group_rounds(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    group_message_id TEXT NOT NULL REFERENCES group_messages(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (round_id, bot_id)
);

-- A part is a board task with one owner. The board keeps its status and owner.
CREATE TABLE group_parts (
    task_id TEXT PRIMARY KEY REFERENCES bot_tasks(id) ON DELETE CASCADE,
    round_id TEXT NOT NULL REFERENCES group_rounds(id) ON DELETE CASCADE,
    position INTEGER NOT NULL
);
CREATE INDEX group_parts_round ON group_parts(round_id, position);

CREATE TABLE group_part_waits (
    task_id TEXT NOT NULL REFERENCES group_parts(task_id) ON DELETE CASCADE,
    after_id TEXT NOT NULL REFERENCES group_parts(task_id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, after_id)
);

ALTER TABLE group_wakes ADD COLUMN phase TEXT NOT NULL DEFAULT 'reply'
    CHECK (phase IN ('take', 'reply', 'note', 'work', 'lead', 'close', 'pause'));
ALTER TABLE group_wakes ADD COLUMN task_id TEXT REFERENCES bot_tasks(id) ON DELETE SET NULL;
-- A failed delivery whose part has already gone back to the list.
ALTER TABLE group_wakes ADD COLUMN settled INTEGER NOT NULL DEFAULT 0 CHECK (settled IN (0, 1));
CREATE INDEX group_wakes_task ON group_wakes(task_id) WHERE task_id IS NOT NULL;

-- A file's chat is a group too. It belongs to its file, so it is not listed with the groups.
ALTER TABLE group_chats ADD COLUMN kind TEXT NOT NULL DEFAULT 'group'
    CHECK (kind IN ('group', 'file'));
ALTER TABLE space_files ADD COLUMN group_id TEXT REFERENCES group_chats(id) ON DELETE SET NULL;
CREATE UNIQUE INDEX space_files_group ON space_files(group_id) WHERE group_id IS NOT NULL;

-- Every bot sits in a file's chat unless the operator removed it there.
CREATE TABLE group_absences (
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, bot_id)
);
