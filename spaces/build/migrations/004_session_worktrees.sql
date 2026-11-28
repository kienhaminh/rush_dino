-- A session's own git worktree inside its project, when it has one (docs/features/spaces.md).
ALTER TABLE build_sessions ADD COLUMN worktree_path TEXT;
