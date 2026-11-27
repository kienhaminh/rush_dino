DROP TABLE build_project_assignments;

ALTER TABLE build_repos DROP COLUMN instructions;
ALTER TABLE build_repos DROP COLUMN default_dispatch_mode;
ALTER TABLE build_repos DROP COLUMN default_execution_mode;
ALTER TABLE build_repos DROP COLUMN description;
ALTER TABLE build_repos ADD COLUMN source_url TEXT;

ALTER TABLE build_sessions DROP COLUMN dispatch_mode;
ALTER TABLE build_sessions DROP COLUMN mode;
