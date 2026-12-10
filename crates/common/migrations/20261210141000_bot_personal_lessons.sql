-- Distilled third-party experience is separate from privileged Memory and Guidance.
CREATE TABLE bot_personal_lessons (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    lesson TEXT NOT NULL COLLATE NOCASE,
    search_text TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, lesson)
);
CREATE INDEX bot_personal_lessons_recent ON bot_personal_lessons (bot_id, created_at DESC);
CREATE TABLE bot_experience_processed (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    processed_at TEXT NOT NULL,
    lesson TEXT COLLATE NOCASE,
    PRIMARY KEY (bot_id, request_id),
    FOREIGN KEY (bot_id, lesson) REFERENCES bot_personal_lessons(bot_id, lesson)
);
-- Failed model calls retry later without blocking newer exchanges.
CREATE TABLE bot_experience_failures (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    retry_after TEXT NOT NULL,
    PRIMARY KEY (bot_id, request_id)
);
