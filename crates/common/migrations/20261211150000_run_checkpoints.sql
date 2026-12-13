-- Snapshots of a repository's working tree taken before a bot's run first changed it (sandbox plan
-- GĐ3, D5), so the operator can put the files back (`rushdino security undo`). The snapshot is a
-- git commit kept alive by `refs/rushdino/checkpoints/<id>` in that repository; restoring first
-- snapshots the files again into `undo_commit`, so an undo can itself be undone.
CREATE TABLE run_checkpoints (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    repo TEXT NOT NULL,
    commit_id TEXT NOT NULL,
    head TEXT,
    untracked_left_out INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    restored_at TEXT,
    undo_commit TEXT,
    UNIQUE (run_id, repo)
);

CREATE INDEX run_checkpoints_repo ON run_checkpoints (repo, created_at);
CREATE INDEX run_checkpoints_bot ON run_checkpoints (bot_id, created_at);
