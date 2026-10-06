//! Epoch retention through the signed public API and real SQLite migrations.
//!
//! Failure scenarios this E2E guards:
//! - retention defaults to disabled, accepts 0..=36500, persists changes, and rejects negative, fractional, or excessive values;
//! - the cleanup route ignores stale on-disk defaults after a config patch, or preview mutates the database;
//! - the age cutoff uses last use, while a reused digest refreshes last_used_at;
//! - old current bindings, recent history, Workflow/task/Variant/trace references, and nested learning evidence fail to protect their Epoch;
//! - stale history remains after cleanup, an expired orphan survives, or a second cleanup is not idempotent;
//! - status totals, unique protection counts, or logical snapshot byte counts diverge from the database;
//! - status does not reflect deletions, GET rewrites the last-cleanup summary, or disabled cleanup overwrites it;
//! - a successful zero-row cleanup fails to persist a fresh summary or that summary disappears after reopening the database;
//! - a failed Epoch deletion prunes history or persists a cleanup summary despite transaction rollback.
//!
//! Writes `$CARGO_TARGET_TMPDIR/epoch_retention.json` for repeatable API evidence.
use crate::{
    project_learning::{project_conversation, setup, Mock},
    support::{
        server::{open_db, write_artifact},
        signed::Signed,
    },
};
use chrono::{Duration, Utc};
use reqwest::{Method, StatusCode};
use rushdino_agent::{
    epoch::{EpochSnapshot, EpochStore},
    system_prompt::PromptLayers,
};
use rushdino_common::AppConfig;
use serde_json::{json, Value};
use std::sync::Arc;

const EXPIRED_ORPHAN: &str = "retention-expired-orphan";
const CURRENT_BINDING: &str = "retention-current-binding";
const RECENT_HISTORY: &str = "retention-recent-history";
const STALE_HISTORY: &str = "retention-stale-history";
const RECENTLY_USED: &str = "retention-recently-used";
const PLAN_REFERENCE: &str = "retention-workflow-reference";
const TASK_REFERENCE: &str = "retention-task-reference";
const VARIANT_REFERENCE: &str = "retention-variant-reference";
const TRACE_REFERENCE: &str = "retention-trace-reference";
const REVIEW_REFERENCE: &str = "retention-review-reference";
const OCCURRENCE_REFERENCE: &str = "retention-occurrence-reference";
const ISSUE_REFERENCE: &str = "retention-issue-reference";

fn timestamp_days_ago(days: i64) -> String {
    (Utc::now() - Duration::days(days)).to_rfc3339()
}

async fn seed_epoch(pool: &sqlx::SqlitePool, id: &str, created_days_ago: i64, used_days_ago: i64) {
    let created_at = timestamp_days_ago(created_days_ago);
    let last_used_at = timestamp_days_ago(used_days_ago);
    sqlx::query(
        "INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at,last_used_at) \
         VALUES (?1,?2,'{}','[]',?2,?3,?4)",
    )
    .bind(id)
    .bind(format!("digest-{id}"))
    .bind(created_at)
    .bind(last_used_at)
    .execute(pool)
    .await
    .expect("seed prompt epoch");
}

async fn patch_retention(api: &Signed, value: Value) -> (StatusCode, Value) {
    api.call(
        Method::PATCH,
        "/api/config",
        Some(json!({"prompt": {"epoch_retention_days": value}})),
    )
    .await
}

async fn epoch_exists(pool: &sqlx::SqlitePool, id: &str) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM prompt_epochs WHERE id=?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("query epoch")
        == 1
}

async fn history_count(pool: &sqlx::SqlitePool, conversation: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id=?")
        .bind(conversation)
        .fetch_one(pool)
        .await
        .expect("query history count")
}

async fn history_entry_exists(pool: &sqlx::SqlitePool, conversation: &str, epoch: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id=? AND epoch_id=?",
    )
    .bind(conversation)
    .bind(epoch)
    .fetch_one(pool)
    .await
    .expect("query history entry")
        == 1
}

async fn epoch_snapshot_bytes(pool: &sqlx::SqlitePool, id: &str) -> i64 {
    let (layers, agents, tool_digest): (String, String, String) =
        sqlx::query_as("SELECT layers_json,agents_json,tool_digest FROM prompt_epochs WHERE id=?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("query Epoch snapshot data");
    (layers.len() + agents.len() + tool_digest.len()) as i64
}

async fn snapshot_bytes_for(pool: &sqlx::SqlitePool, ids: &[&str]) -> i64 {
    let mut bytes = 0;
    for id in ids {
        bytes += epoch_snapshot_bytes(pool, id).await;
    }
    bytes
}

async fn assert_status_matches_database(pool: &sqlx::SqlitePool, status: &Value) {
    let total_epochs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prompt_epochs")
        .fetch_one(pool)
        .await
        .expect("query total Epoch count");
    let total_history: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversation_epoch_history")
        .fetch_one(pool)
        .await
        .expect("query total history count");
    let snapshot_rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT layers_json,agents_json,tool_digest FROM prompt_epochs")
            .fetch_all(pool)
            .await
            .expect("query total Epoch snapshots");
    let snapshot_bytes: i64 = snapshot_rows
        .iter()
        .map(|(layers, agents, tool_digest)| {
            (layers.len() + agents.len() + tool_digest.len()) as i64
        })
        .sum();
    assert_eq!(status["totalEpochs"].as_i64(), Some(total_epochs));
    assert_eq!(status["totalHistoryEntries"].as_i64(), Some(total_history));
    assert_eq!(status["snapshotBytes"].as_i64(), Some(snapshot_bytes));
    let checked_at = status["checkedAt"].as_str().expect("status checkedAt");
    chrono::DateTime::parse_from_rfc3339(checked_at).expect("RFC3339 checkedAt");
}

async fn persisted_last_cleanup(pool: &sqlx::SqlitePool) -> Value {
    let stored: String =
        sqlx::query_scalar("SELECT last_cleanup_json FROM epoch_retention_state WHERE id=1")
            .fetch_one(pool)
            .await
            .expect("persisted cleanup summary");
    serde_json::from_str(&stored).expect("decode persisted cleanup summary")
}

async fn seed_references(pool: &sqlx::SqlitePool, project: &str, conversation: &str) {
    for id in [
        CURRENT_BINDING,
        RECENT_HISTORY,
        STALE_HISTORY,
        PLAN_REFERENCE,
        TASK_REFERENCE,
        VARIANT_REFERENCE,
        TRACE_REFERENCE,
        REVIEW_REFERENCE,
        OCCURRENCE_REFERENCE,
        ISSUE_REFERENCE,
    ] {
        seed_epoch(pool, id, 90, 90).await;
    }

    sqlx::query("DELETE FROM conversation_epochs WHERE conversation_id=?")
        .bind(conversation)
        .execute(pool)
        .await
        .expect("clear initial binding");
    sqlx::query("DELETE FROM conversation_epoch_history WHERE conversation_id=?")
        .bind(conversation)
        .execute(pool)
        .await
        .expect("clear initial history");
    let old = timestamp_days_ago(90);
    let recent = timestamp_days_ago(10);
    sqlx::query(
        "INSERT INTO conversation_epochs (conversation_id,epoch_id,bound_at,variant) VALUES (?1,?2,?3,'operator')",
    )
    .bind(conversation)
    .bind(CURRENT_BINDING)
    .bind(&old)
    .execute(pool)
    .await
    .expect("seed current binding");
    for (epoch, bound_at) in [
        (CURRENT_BINDING, old.as_str()),
        (RECENT_HISTORY, recent.as_str()),
        (STALE_HISTORY, old.as_str()),
        (PLAN_REFERENCE, old.as_str()),
    ] {
        sqlx::query(
            "INSERT INTO conversation_epoch_history (conversation_id,epoch_id,bound_at) VALUES (?1,?2,?3)",
        )
        .bind(conversation)
        .bind(epoch)
        .bind(bound_at)
        .execute(pool)
        .await
        .expect("seed conversation epoch history");
    }

    sqlx::query(
        "INSERT INTO workflow_run_epochs (workflow_id,epoch_id,bound_at) VALUES ('retention-workflow',?1,?2)",
    )
    .bind(PLAN_REFERENCE)
    .bind(&old)
    .execute(pool)
    .await
    .expect("seed Workflow reference");
    sqlx::query(
        "INSERT INTO command_tasks (id,owner_id,project_id,conversation_id,run_id,admitted_by,objective,mode,checks,candidates,state,version,max_admissions,admissions_used,deadline_at,catalog_version,catalog_hash,epoch_id,created_at,updated_at) \
         VALUES ('retention-task','local',?1,?2,'retention-task-run','operator','fixture','observe','[]','[]','expired',1,1,0,?3,1,'fixture',?4,?3,?3)",
    )
    .bind(project)
    .bind(conversation)
    .bind(&old)
    .bind(TASK_REFERENCE)
    .execute(pool)
    .await
    .expect("seed command task reference");
    sqlx::query(
        "INSERT INTO variants (id,digest,spec_json,epoch_id,tokens_json,created_at) VALUES ('retention-variant','retention-variant-digest','{}',?1,'[]',?2)",
    )
    .bind(VARIANT_REFERENCE)
    .bind(&old)
    .execute(pool)
    .await
    .expect("seed Variant reference");
    sqlx::query(
        "INSERT INTO trace_spans (span_id,trace_id,kind,name,status,epoch_id,started_at,created_at) VALUES ('retention-span','retention-trace','request','request','ok',?1,?2,?2)",
    )
    .bind(TRACE_REFERENCE)
    .bind(&old)
    .execute(pool)
    .await
    .expect("seed trace reference");
    sqlx::query(
        "INSERT INTO learning_reviews (id,project_id,created_at,analyzed_episodes,skipped_episodes,rejected_findings,corpus_hash,findings_json) VALUES ('retention-review',?1,?2,1,0,0,'fixture','[{\"evidence\":[{\"epochId\":\"retention-review-reference\"}]}]')",
    )
    .bind(project)
    .bind(&old)
    .execute(pool)
    .await
    .expect("seed learning review evidence reference");
    sqlx::query(
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) VALUES ('retention-issue',?1,'learning_review','retention-key',1,'[{\"epochId\":\"retention-issue-reference\"}]',?2,?2)",
    )
    .bind(project)
    .bind(&old)
    .execute(pool)
    .await
    .expect("seed learning issue evidence reference");
    sqlx::query(
        "INSERT INTO learning_issue_occurrences (issue_id,run_id,evidence_json,created_at) VALUES ('retention-issue','retention-run','[{\"epochId\":\"retention-occurrence-reference\"}]',?1)",
    )
    .bind(old)
    .execute(pool)
    .await
    .expect("seed issue occurrence evidence reference");
}

fn reusable_snapshot() -> EpochSnapshot {
    EpochSnapshot {
        layers: PromptLayers {
            l1_static: "retention capture fixture".to_owned(),
            l2_slow: String::new(),
            l3_fast: String::new(),
            project_context: String::new(),
            learning: String::new(),
            team_learning: String::new(),
        },
        agents: Vec::new(),
        tool_digest: "retention capture tool digest".to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn epoch_retention_config_preview_cleanup_and_protection_contract() {
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), Mock::new("{}".to_owned())).await;
    let config_path = home.path().join("config.toml");
    let saved_config = std::fs::read_to_string(&config_path).expect("read saved config");
    let mut removed_retention_setting = 0;
    let legacy_config = saved_config
        .lines()
        .filter(|line| {
            let retention_setting = line.trim_start().starts_with("epoch_retention_days =");
            removed_retention_setting += usize::from(retention_setting);
            !retention_setting
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(removed_retention_setting, 1, "new config writes the field");
    std::fs::write(&config_path, legacy_config).expect("write legacy config without retention");
    let legacy_config = AppConfig::load_from_path(&config_path).expect("load legacy config");
    assert_eq!(legacy_config.prompt.epoch_retention_days, 0);
    let (project, conversation) = project_conversation(&api, &pool, "Epoch Retention").await;

    let initial_config = api.get("/api/config").await;
    assert_eq!(initial_config["prompt"]["epoch_retention_days"], 0);
    seed_epoch(&pool, EXPIRED_ORPHAN, 90, 90).await;
    let disabled_preview = api.get("/api/epochs/retention").await;
    assert_eq!(disabled_preview["retentionDays"], 0);
    assert_eq!(disabled_preview["epochsEligible"], 0);
    assert_eq!(disabled_preview["historyEntriesEligible"], 0);
    assert_eq!(disabled_preview["status"]["eligibleEpochs"], 0);
    assert_eq!(disabled_preview["status"]["eligibleHistoryEntries"], 0);
    assert_eq!(disabled_preview["status"]["eligibleSnapshotBytes"], 0);
    assert!(disabled_preview["lastCleanup"].is_null());
    assert_status_matches_database(&pool, &disabled_preview["status"]).await;
    let disabled_cleanup = api.post("/api/epochs/retention", json!({})).await;
    assert_eq!(disabled_cleanup["epochsDeleted"], 0);
    assert_eq!(disabled_cleanup["status"]["eligibleEpochs"], 0);
    assert!(disabled_cleanup["lastCleanup"].is_null());
    assert_status_matches_database(&pool, &disabled_cleanup["status"]).await;
    assert!(epoch_exists(&pool, EXPIRED_ORPHAN).await);
    let cleanup_state_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM epoch_retention_state")
        .fetch_one(&pool)
        .await
        .expect("query cleanup state before any enabled run");
    assert_eq!(
        cleanup_state_count, 0,
        "disabled cleanup must not persist a run"
    );

    for invalid in [json!(-1), json!(45.5), json!(36_501)] {
        let (status, response) = patch_retention(&api, invalid).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "invalid config: {response}"
        );
    }
    let rejected_config = AppConfig::load_from_path(&home.path().join("config.toml"))
        .expect("reload rejected config");
    assert_eq!(rejected_config.prompt.epoch_retention_days, 0);
    let (status, max_config) = patch_retention(&api, json!(36_500)).await;
    assert_eq!(status, StatusCode::OK, "valid upper bound: {max_config}");
    assert_eq!(max_config["prompt"]["epoch_retention_days"], 36_500);
    let reloaded =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("reload saved config");
    assert_eq!(reloaded.prompt.epoch_retention_days, 36_500);
    let (status, zero_config) = patch_retention(&api, json!(0)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "zero disables cleanup: {zero_config}"
    );
    assert_eq!(zero_config["prompt"]["epoch_retention_days"], 0);

    seed_references(&pool, &project, &conversation).await;
    sqlx::query("UPDATE prompt_epochs SET layers_json=?1 WHERE id=?2")
        .bind(r#"{"unicode":"é🦖"}"#)
        .bind(RECENT_HISTORY)
        .execute(&pool)
        .await
        .expect("seed multibyte snapshot fixture");
    seed_epoch(&pool, RECENTLY_USED, 90, 5).await;
    let store = EpochStore::new(Arc::new(pool.clone()));
    let snapshot = reusable_snapshot();
    let captured = store
        .capture(snapshot.clone())
        .await
        .expect("capture reusable epoch");
    let old = timestamp_days_ago(90);
    sqlx::query("UPDATE prompt_epochs SET created_at=?1,last_used_at=?1 WHERE id=?2")
        .bind(&old)
        .bind(&captured.id)
        .execute(&pool)
        .await
        .expect("age reused epoch before recapture");
    let reused = store
        .capture(snapshot)
        .await
        .expect("reuse and touch existing epoch");
    assert_eq!(
        reused.id, captured.id,
        "digest reuse must keep the Epoch id"
    );
    let touched: String = sqlx::query_scalar("SELECT last_used_at FROM prompt_epochs WHERE id=?")
        .bind(&captured.id)
        .fetch_one(&pool)
        .await
        .expect("last used timestamp");
    assert_ne!(touched, old, "capture reuse must advance last_used_at");

    let (status, active_config) = patch_retention(&api, json!(45)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "arbitrary retention: {active_config}"
    );
    assert_eq!(active_config["prompt"]["epoch_retention_days"], 45);
    let reloaded =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("reload 45-day config");
    assert_eq!(reloaded.prompt.epoch_retention_days, 45);

    let history_before = history_count(&pool, &conversation).await;
    let preview = api.get("/api/epochs/retention").await;
    assert_eq!(preview["retentionDays"], 45);
    assert_eq!(preview["epochsEligible"], 2);
    assert_eq!(preview["historyEntriesEligible"], 1);
    assert_eq!(preview["epochsDeleted"], 0);
    assert_eq!(preview["historyEntriesDeleted"], 0);
    assert_eq!(preview["status"]["eligibleEpochs"], 2);
    assert_eq!(preview["status"]["eligibleHistoryEntries"], 1);
    assert_eq!(preview["status"]["protectedEpochs"], 9);
    assert_eq!(preview["lastCleanup"], Value::Null);
    assert_status_matches_database(&pool, &preview["status"]).await;
    let eligible_snapshot_bytes = snapshot_bytes_for(&pool, &[EXPIRED_ORPHAN, STALE_HISTORY]).await;
    assert_eq!(
        preview["status"]["eligibleSnapshotBytes"].as_i64(),
        Some(eligible_snapshot_bytes)
    );
    let preview_epoch_count = preview["status"]["totalEpochs"].as_i64().unwrap();
    let preview_history_count = preview["status"]["totalHistoryEntries"].as_i64().unwrap();
    let preview_snapshot_bytes = preview["status"]["snapshotBytes"].as_i64().unwrap();
    assert!(epoch_exists(&pool, EXPIRED_ORPHAN).await);
    assert!(epoch_exists(&pool, STALE_HISTORY).await);
    assert_eq!(history_count(&pool, &conversation).await, history_before);

    let cleanup = api.post("/api/epochs/retention", json!({})).await;
    assert_eq!(cleanup["retentionDays"], 45);
    assert_eq!(cleanup["epochsEligible"], 2);
    assert_eq!(cleanup["historyEntriesEligible"], 1);
    assert_eq!(cleanup["epochsDeleted"], 2);
    assert_eq!(cleanup["historyEntriesDeleted"], 1);
    assert_eq!(cleanup["lastCleanup"]["retentionDays"], 45);
    assert_eq!(cleanup["lastCleanup"]["epochsDeleted"], 2);
    assert_eq!(cleanup["lastCleanup"]["historyEntriesDeleted"], 1);
    assert_eq!(
        cleanup["lastCleanup"]["snapshotBytesDeleted"].as_i64(),
        Some(eligible_snapshot_bytes)
    );
    let completed_at = cleanup["lastCleanup"]["completedAt"]
        .as_str()
        .expect("cleanup completedAt");
    chrono::DateTime::parse_from_rfc3339(completed_at).expect("RFC3339 completedAt");
    assert_eq!(
        cleanup["status"]["totalEpochs"].as_i64(),
        Some(preview_epoch_count - 2)
    );
    assert_eq!(
        cleanup["status"]["totalHistoryEntries"].as_i64(),
        Some(preview_history_count - 1)
    );
    assert_eq!(
        cleanup["status"]["snapshotBytes"].as_i64(),
        Some(preview_snapshot_bytes - eligible_snapshot_bytes)
    );
    assert_eq!(cleanup["status"]["protectedEpochs"], 9);
    assert_eq!(cleanup["status"]["eligibleEpochs"], 0);
    assert_eq!(cleanup["status"]["eligibleHistoryEntries"], 0);
    assert_eq!(cleanup["status"]["eligibleSnapshotBytes"], 0);
    assert_status_matches_database(&pool, &cleanup["status"]).await;
    assert!(!epoch_exists(&pool, EXPIRED_ORPHAN).await);
    assert!(!epoch_exists(&pool, STALE_HISTORY).await);
    assert!(epoch_exists(&pool, CURRENT_BINDING).await);
    assert!(epoch_exists(&pool, RECENT_HISTORY).await);
    assert!(epoch_exists(&pool, RECENTLY_USED).await);
    assert!(epoch_exists(&pool, captured.id.as_str()).await);
    for protected in [
        PLAN_REFERENCE,
        TASK_REFERENCE,
        VARIANT_REFERENCE,
        TRACE_REFERENCE,
        REVIEW_REFERENCE,
        OCCURRENCE_REFERENCE,
        ISSUE_REFERENCE,
    ] {
        assert!(
            epoch_exists(&pool, protected).await,
            "protected Epoch {protected}"
        );
    }
    let remaining_history: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id=? AND epoch_id=?",
    )
    .bind(&conversation)
    .bind(STALE_HISTORY)
    .fetch_one(&pool)
    .await
    .expect("stale history count");
    assert_eq!(remaining_history, 0, "expired stale history must be pruned");
    for protected_history in [CURRENT_BINDING, RECENT_HISTORY, PLAN_REFERENCE] {
        assert!(
            history_entry_exists(&pool, &conversation, protected_history).await,
            "protected conversation history {protected_history}"
        );
    }
    let reopened_pool = open_db(home.path()).await;
    let stored_after_cleanup = persisted_last_cleanup(&reopened_pool).await;
    assert_eq!(stored_after_cleanup, cleanup["lastCleanup"]);
    let after_cleanup_get = api.get("/api/epochs/retention").await;
    assert_eq!(after_cleanup_get["lastCleanup"], cleanup["lastCleanup"]);
    assert_status_matches_database(&pool, &after_cleanup_get["status"]).await;
    assert_eq!(
        persisted_last_cleanup(&reopened_pool).await,
        cleanup["lastCleanup"],
        "GET must not rewrite the saved cleanup summary"
    );

    let (status, disabled_config) = patch_retention(&api, json!(0)).await;
    assert_eq!(status, StatusCode::OK, "disable after a cleanup run");
    assert_eq!(disabled_config["prompt"]["epoch_retention_days"], 0);
    let disabled_after_cleanup = api.post("/api/epochs/retention", json!({})).await;
    assert_eq!(disabled_after_cleanup["status"]["eligibleEpochs"], 0);
    assert_eq!(
        disabled_after_cleanup["status"]["eligibleHistoryEntries"],
        0
    );
    assert_eq!(
        disabled_after_cleanup["lastCleanup"],
        cleanup["lastCleanup"]
    );
    assert_status_matches_database(&pool, &disabled_after_cleanup["status"]).await;
    assert_eq!(
        persisted_last_cleanup(&reopened_pool).await,
        cleanup["lastCleanup"],
        "disabled POST must preserve the previous successful summary"
    );

    let (status, enabled_config) = patch_retention(&api, json!(45)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "enable cleanup with no eligible Epochs"
    );
    let second_cleanup = api.post("/api/epochs/retention", json!({})).await;
    assert_eq!(second_cleanup["epochsEligible"], 0);
    assert_eq!(second_cleanup["historyEntriesEligible"], 0);
    assert_eq!(second_cleanup["epochsDeleted"], 0);
    assert_eq!(second_cleanup["historyEntriesDeleted"], 0);
    assert_eq!(second_cleanup["lastCleanup"]["retentionDays"], 45);
    assert_eq!(second_cleanup["lastCleanup"]["epochsDeleted"], 0);
    assert_eq!(second_cleanup["lastCleanup"]["historyEntriesDeleted"], 0);
    assert_eq!(second_cleanup["lastCleanup"]["snapshotBytesDeleted"], 0);
    assert_ne!(second_cleanup["lastCleanup"], cleanup["lastCleanup"]);
    let zero_completed_at = second_cleanup["lastCleanup"]["completedAt"]
        .as_str()
        .expect("zero-row completedAt");
    chrono::DateTime::parse_from_rfc3339(zero_completed_at).expect("RFC3339 zero-row completedAt");
    assert_status_matches_database(&pool, &second_cleanup["status"]).await;
    assert_eq!(
        persisted_last_cleanup(&reopened_pool).await,
        second_cleanup["lastCleanup"],
        "zero-row cleanup must refresh the persisted summary"
    );

    const ROLLBACK_EPOCH: &str = "retention-rollback-epoch";
    seed_epoch(&pool, ROLLBACK_EPOCH, 90, 90).await;
    let old = timestamp_days_ago(90);
    sqlx::query(
        "INSERT INTO conversation_epoch_history (conversation_id,epoch_id,bound_at) VALUES (?1,?2,?3)",
    )
    .bind(&conversation)
    .bind(ROLLBACK_EPOCH)
    .bind(old)
    .execute(&pool)
    .await
    .expect("seed history for rollback case");
    sqlx::query(
        "CREATE TRIGGER reject_retention_epoch_delete BEFORE DELETE ON prompt_epochs WHEN OLD.id='retention-rollback-epoch' BEGIN SELECT RAISE(ABORT, 'fixture rejects Epoch deletion'); END",
    )
    .execute(&pool)
    .await
    .expect("install cleanup failure trigger");
    let (failed_status, failed_body) = api
        .call(Method::POST, "/api/epochs/retention", Some(json!({})))
        .await;
    assert_eq!(
        failed_status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{failed_body}"
    );
    assert!(epoch_exists(&pool, ROLLBACK_EPOCH).await);
    assert!(history_entry_exists(&pool, &conversation, ROLLBACK_EPOCH).await);
    assert_eq!(
        persisted_last_cleanup(&reopened_pool).await,
        second_cleanup["lastCleanup"],
        "failed cleanup must not commit a new summary"
    );
    let after_failure_get = api.get("/api/epochs/retention").await;
    assert_eq!(after_failure_get["epochsEligible"], 1);
    assert_eq!(after_failure_get["historyEntriesEligible"], 1);
    assert_eq!(after_failure_get["status"]["eligibleEpochs"], 1);
    assert_eq!(after_failure_get["status"]["eligibleHistoryEntries"], 1);
    assert_eq!(
        after_failure_get["status"]["eligibleSnapshotBytes"].as_i64(),
        Some(epoch_snapshot_bytes(&pool, ROLLBACK_EPOCH).await)
    );
    assert_eq!(
        after_failure_get["lastCleanup"],
        second_cleanup["lastCleanup"]
    );
    assert_status_matches_database(&pool, &after_failure_get["status"]).await;
    assert_eq!(
        persisted_last_cleanup(&reopened_pool).await,
        second_cleanup["lastCleanup"],
        "GET after rollback must preserve the prior summary"
    );
    sqlx::query("DROP TRIGGER reject_retention_epoch_delete")
        .execute(&pool)
        .await
        .expect("remove cleanup failure trigger");

    write_artifact(
        "epoch_retention.json",
        &json!({
            "disabledPreview": disabled_preview,
            "disabledCleanup": disabled_cleanup,
            "activeConfig": active_config,
            "preview": preview,
            "cleanup": cleanup,
            "afterCleanupGet": after_cleanup_get,
            "disabledAfterCleanup": disabled_after_cleanup,
            "enabledConfig": enabled_config,
            "zeroRowCleanup": second_cleanup,
            "failedCleanup": {"status": failed_status.as_u16(), "body": failed_body},
            "afterFailureGet": after_failure_get,
            "retainedEpochs": [CURRENT_BINDING, RECENT_HISTORY, RECENTLY_USED, captured.id.as_str(), PLAN_REFERENCE, TASK_REFERENCE, VARIANT_REFERENCE, TRACE_REFERENCE, REVIEW_REFERENCE, OCCURRENCE_REFERENCE, ISSUE_REFERENCE],
        }),
    );
}
