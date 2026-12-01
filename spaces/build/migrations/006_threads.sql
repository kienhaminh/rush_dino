-- Threads: the named strands Dino splits a Build Session's work into (docs/features/spaces.md#threads-and-progress).
-- A thread stores only its name, description and order; its progress is always read from the
-- session's board tasks labelled `build-thread:<id>`, never stored. Threads go with their session.
CREATE TABLE build_threads (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES build_sessions(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX build_threads_session_idx
    ON build_threads(session_id, position);
