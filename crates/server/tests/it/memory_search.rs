//! A turn writes no memory, and `rushdino memory search` reads the notes bots keep (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - a turn writes MEMORY.md or a note;
//! - a note is missing from memory search, or leaks into a search it does not match;
//! - the agent template still asks agents to record or curate memory.
//!
//! Writes `$CARGO_TARGET_TMPDIR/memory_search.json`.

use crate::support::{
    mock_provider::{setup, Mock},
    server::write_artifact,
    signed::Signed,
};
use serde_json::{json, Value};

const ORIGINAL_MEMORY: &str = "# Memory\n\nORIGINAL_MEMORY_MARKER keep me.\n";
/// `rushdino memory search` as the operator.
async fn memory_search(api: &Signed, args: Value) -> Value {
    api.post("/api/search/memory", json!({"args": args})).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_turn_writes_no_memory_and_search_reads_notes() {
    let home = tempfile::tempdir().expect("home");
    let mock = Mock::new("Done.".to_owned());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let home = home.path();
    std::fs::write(home.join("MEMORY.md"), ORIGINAL_MEMORY).unwrap();
    api.turn("desktop", "hello").await;
    assert_eq!(
        std::fs::read_to_string(home.join("MEMORY.md")).unwrap(),
        ORIGINAL_MEMORY
    );
    let written: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_lessons")
        .fetch_one(&pool)
        .await
        .expect("notes");
    assert_eq!(written, 0, "a turn wrote a note");

    sqlx::query(
        "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at)
         VALUES('note','general','main','GLOBAL_MARKER use tabs','bot','2026-12-01T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("note");
    let found = memory_search(&api, json!({"query": "GLOBAL_MARKER tabs"})).await;
    assert_eq!(
        found["lessons"][0]["content"], "GLOBAL_MARKER use tabs",
        "{found}"
    );
    let unrelated = memory_search(&api, json!({"query": "UNRELATED_ZZZ"})).await;
    assert_eq!(unrelated["lessons"], json!([]), "{unrelated}");

    let main_prompt = mock.requests.lock().unwrap()[0]["messages"][0].to_string();
    for curation in [
        "Memory Maintenance",
        "update MEMORY.md",
        "curated",
        "record it with `memory_write`",
    ] {
        assert!(!main_prompt.contains(curation), "{curation}: {main_prompt}");
    }

    write_artifact("memory_search.json", &json!({"search": found}));
}
