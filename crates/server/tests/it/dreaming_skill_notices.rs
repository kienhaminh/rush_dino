//! Pending skill reviews remain visible across scopes until decided.
use crate::support::{
    dreaming::DreamEnv,
    server::{open_db, write_artifact},
};
use serde_json::json;

#[tokio::test]
async fn pending_reviews_include_each_scope_and_exclude_decided() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let pool = open_db(home.path()).await;
    for (id, scope, status, created) in [
        ("global-pending", "global", "proposed", "2026-01-01"),
        ("project-pending", "project-a", "proposed", "2026-01-02"),
        ("decided", "project-b", "dismissed", "2026-01-03"),
    ] {
        sqlx::query("INSERT INTO dream_runs (id,scope,trigger,status,started_at) VALUES (?1,?2,'manual','completed',?3)")
            .bind(id).bind(scope).bind(created).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_skill_proposals (id,dream_id,scope,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) VALUES (?1,?1,?2,'handoff','hash','candidate','diff','reason','[]',1,?3,?4)")
            .bind(id).bind(scope).bind(status).bind(created).execute(&pool).await.unwrap();
    }
    let result = env.api().get("/api/dreams/pending-skill-reviews").await;
    assert_eq!(
        result,
        json!({"proposals": [
            {"id":"project-pending", "scope":"project-a", "skill":"handoff", "rationale":"reason", "createdAt":"2026-01-02"},
            {"id":"global-pending", "scope":"global", "skill":"handoff", "rationale":"reason", "createdAt":"2026-01-01"}
        ]})
    );
    sqlx::query(
        "UPDATE dream_skill_proposals SET status='acknowledged' WHERE id='project-pending'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let after = env.api().get("/api/dreams/pending-skill-reviews").await;
    assert_eq!(after["proposals"].as_array().unwrap().len(), 1);
    assert_eq!(after["proposals"][0]["id"], "global-pending");
    write_artifact(
        "dreaming_skill_notices.json",
        &json!({"before":result,"after":after}),
    );
}
