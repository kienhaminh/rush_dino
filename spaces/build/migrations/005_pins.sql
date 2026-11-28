-- When the operator pinned a project or session to the Build sidebar's Pinned list (docs/features/web-app.md).
ALTER TABLE build_repos ADD COLUMN pinned_at TEXT;
ALTER TABLE build_sessions ADD COLUMN pinned_at TEXT;
