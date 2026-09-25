-- Coding shares the invocation authority and immutable result registry.
DROP TRIGGER orchestration_result_archives_immutable;
DROP TRIGGER orchestration_result_archives_durable;
DROP INDEX orchestration_result_archives_work;
ALTER TABLE orchestration_result_archives RENAME TO orchestration_result_archives_previous;
CREATE TABLE orchestration_result_archives (
 invocation_id TEXT PRIMARY KEY NOT NULL REFERENCES orchestration_invocations(invocation_id) ON DELETE RESTRICT,
 archive_id TEXT NOT NULL UNIQUE,
 kind TEXT NOT NULL CHECK(kind IN ('probe','planning','coding')),
 owner_id TEXT NOT NULL, work_id TEXT NOT NULL,
 payload_digest TEXT NOT NULL CHECK(length(payload_digest)=64),
 process_identity_json TEXT NOT NULL, registered_at TEXT NOT NULL,
 FOREIGN KEY(owner_id,work_id) REFERENCES orchestration_works(owner_id,work_id) ON DELETE RESTRICT
);
INSERT INTO orchestration_result_archives SELECT * FROM orchestration_result_archives_previous;
DROP TABLE orchestration_result_archives_previous;
CREATE INDEX orchestration_result_archives_work ON orchestration_result_archives(owner_id,work_id,registered_at);
CREATE TRIGGER orchestration_result_archives_immutable BEFORE UPDATE ON orchestration_result_archives
BEGIN SELECT RAISE(ABORT,'result archive registration is immutable'); END;
CREATE TRIGGER orchestration_result_archives_durable BEFORE DELETE ON orchestration_result_archives
BEGIN SELECT RAISE(ABORT,'result archive registration is durable'); END;

CREATE TABLE orchestration_worktrees (
 run_id TEXT PRIMARY KEY NOT NULL REFERENCES orchestration_runs(run_id) ON DELETE RESTRICT,
 owner_id TEXT NOT NULL, work_id TEXT NOT NULL, record_json TEXT NOT NULL, created_at TEXT NOT NULL,
 FOREIGN KEY(owner_id,work_id) REFERENCES orchestration_works(owner_id,work_id) ON DELETE RESTRICT
);
CREATE TRIGGER orchestration_worktrees_immutable BEFORE UPDATE ON orchestration_worktrees
BEGIN SELECT RAISE(ABORT,'worktree identity is immutable'); END;
CREATE TRIGGER orchestration_worktrees_durable BEFORE DELETE ON orchestration_worktrees
BEGIN SELECT RAISE(ABORT,'worktrees are durable'); END;

CREATE TABLE orchestration_coding_attempts (
 attempt_id TEXT PRIMARY KEY NOT NULL REFERENCES orchestration_invocations(invocation_id) ON DELETE RESTRICT,
 owner_id TEXT NOT NULL, work_id TEXT NOT NULL,
 revision_id TEXT NOT NULL REFERENCES orchestration_revisions(revision_id) ON DELETE RESTRICT,
 run_id TEXT NOT NULL REFERENCES orchestration_worktrees(run_id) ON DELETE RESTRICT,
 node_id TEXT NOT NULL, connection_id TEXT NOT NULL, context_fingerprint TEXT NOT NULL,
 evidence_ids_json TEXT NOT NULL, input_json TEXT NOT NULL, input_digest TEXT NOT NULL,
 token_limit INTEGER NOT NULL, state TEXT NOT NULL CHECK(state IN ('pending','unknown','result_recorded','failed')),
 outcome_code TEXT, candidate_id TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 UNIQUE(run_id,node_id),
 FOREIGN KEY(owner_id,work_id) REFERENCES orchestration_works(owner_id,work_id) ON DELETE RESTRICT
);
CREATE TRIGGER orchestration_coding_identity_immutable
BEFORE UPDATE OF attempt_id,owner_id,work_id,revision_id,run_id,node_id,connection_id,context_fingerprint,evidence_ids_json,input_json,input_digest,token_limit,created_at ON orchestration_coding_attempts
BEGIN SELECT RAISE(ABORT,'coding identity is immutable'); END;
CREATE TRIGGER orchestration_coding_outcome_immutable BEFORE UPDATE ON orchestration_coding_attempts
WHEN OLD.state NOT IN ('pending','unknown')
BEGIN SELECT RAISE(ABORT,'coding outcome is immutable'); END;
CREATE TRIGGER orchestration_coding_durable BEFORE DELETE ON orchestration_coding_attempts
BEGIN SELECT RAISE(ABORT,'coding attempts are durable'); END;
CREATE TABLE orchestration_candidates (
 candidate_id TEXT PRIMARY KEY NOT NULL,
 attempt_id TEXT NOT NULL UNIQUE REFERENCES orchestration_coding_attempts(attempt_id) ON DELETE RESTRICT,
 owner_id TEXT NOT NULL, work_id TEXT NOT NULL, revision_id TEXT NOT NULL,
 run_id TEXT NOT NULL, digest TEXT NOT NULL CHECK(length(digest)=64), created_at TEXT NOT NULL,
 FOREIGN KEY(owner_id,work_id) REFERENCES orchestration_works(owner_id,work_id) ON DELETE RESTRICT
);
CREATE TRIGGER orchestration_candidates_immutable BEFORE UPDATE ON orchestration_candidates
BEGIN SELECT RAISE(ABORT,'candidates are immutable'); END;
CREATE TRIGGER orchestration_candidates_durable BEFORE DELETE ON orchestration_candidates
BEGIN SELECT RAISE(ABORT,'candidates are durable'); END;
