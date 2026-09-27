-- The per-file manifest of an isolated workspace's diff: path, change, modes
-- and base/current digests, and whether every change was listed.
ALTER TABLE command_workspace_diffs ADD COLUMN files TEXT;
