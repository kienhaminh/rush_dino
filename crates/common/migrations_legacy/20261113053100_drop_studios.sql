-- Studios are retired (ADR 0102): a Space owns its interface. Drops the Studio tables;
-- their rows are development data and are not preserved.
DROP TABLE IF EXISTS studio_sessions;
DROP TABLE IF EXISTS studio_revisions;
DROP TABLE IF EXISTS studios;
