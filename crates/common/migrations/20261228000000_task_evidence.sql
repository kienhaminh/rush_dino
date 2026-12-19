CREATE TABLE task_evidence (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    summary TEXT,
    urls_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(urls_json)),
    merged_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(merged_json)),
    verification_pending INTEGER NOT NULL DEFAULT 0,
    recorded_at TEXT NOT NULL
);
-- Preserve existing bare links independently of history trimming.
INSERT INTO task_evidence(task_id, urls_json, verification_pending, recorded_at)
SELECT id, json_array(trim(expected_proof)), lower(expected_proof) LIKE '%github.com/%/pull/%', updated_at
FROM bot_tasks WHERE trim(expected_proof) LIKE 'https://%' AND trim(expected_proof) NOT GLOB '*[ ' || char(9) || char(10) || char(13) || ']*';
