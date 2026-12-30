//! Task edits must stay within a live grant until the device returns the saved entry.
use super::{
    tests::{complete, request, space_with_device_grant, PAYLOADS},
    *,
};

const FILE: &str = "9e8ee78f-23ac-4d76-8c54-b117ee43caac";
const SAVED: &str = "2026-12-22T02:00:00Z";

async fn linked() -> (tempfile::TempDir, SqlitePool) {
    let temp = tempfile::tempdir().unwrap();
    let pool = space_with_device_grant(&temp).await;
    sqlx::query(
        "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at)
        VALUES ('s',?,'notes.md','doc',90,'rev')",
    )
    .bind(FILE)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,execution_conversation_id,goal,status,run_id,lease_token,lease_expires_at)
        VALUES('t','key','1','{}','owner','bot','chat','edit','in_progress','run','lease',unixepoch()+120)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO task_artifact_access(task_id,revision,path,region,local_id,grant_hash)
        SELECT 't',1,path,'intro',local_id,token_hash FROM space_local_entries JOIN space_local_grants USING(space_id)")
        .execute(&pool).await.unwrap();
    (temp, pool)
}

fn scope() -> EditScope {
    EditScope {
        expected_grant: None,
        origin_run_id: None,
        file_id: Some(FILE.into()),
        region_id: Some("intro".into()),
        region_hash: Some("hash".into()),
        base_revision: Some("rev".into()),
        run: Some("run".into()),
    }
}

async fn edit(pool: &SqlitePool, op: &str, scope: EditScope) -> Result<Value> {
    let edits = Creation::Edits(vec![TextEdit {
        old_text: "before".into(),
        new_text: "after".into(),
        replace_all: false,
    }]);
    save_file(pool, "s", "notes.md", op, edits, "bot", "chat", scope).await
}

async fn claim(pool: &SqlitePool, supports_markdown_sections: bool) -> Value {
    let req = Request {
        bot_access: true,
        supports_create: true,
        supports_files: true,
        supports_markdown_sections,
        ..request("claim", None)
    };
    execute(pool, "s", req).await.unwrap().0["job"].clone()
}

fn entry() -> CompletedEntry {
    CompletedEntry {
        id: FILE.into(),
        path: "notes.md".into(),
        kind: super::super::kinds::FileKind::Doc,
        size: Some(89),
        modified_at: Some(SAVED.into()),
    }
}

#[tokio::test]
async fn task_edit_requires_current_file_region_and_lease() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    for invalid in [
        EditScope {
            region_id: Some("other".into()),
            ..scope()
        },
        EditScope {
            file_id: Some(Uuid::new_v4().to_string()),
            ..scope()
        },
        EditScope {
            run: Some("other".into()),
            ..scope()
        },
        EditScope {
            region_hash: None,
            ..scope()
        },
        EditScope {
            base_revision: None,
            ..scope()
        },
    ] {
        assert!(edit(&pool, "save", invalid).await.is_err());
    }
    edit(&pool, "save", scope()).await.unwrap();
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(edit(&pool, "late", scope()).await.is_err());
    assert!(claim(&pool, true).await.is_null());
    assert_eq!(
        status_for(&pool, "s", "save", "bot", "chat").await.unwrap()["state"],
        "invalidated"
    );
}

#[tokio::test]
async fn only_section_capable_devices_can_return_a_task_edit_receipt() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    edit(&pool, "save", scope()).await.unwrap();
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    let edit = &job["edit"];
    assert_eq!(edit["file_id"], FILE);
    assert_eq!(edit["region_id"], "intro");
    assert_eq!(edit["region_hash"], "hash");
    assert_eq!(edit["base_revision"], "rev");
    assert_eq!(edit["task_id"], "t");
    for invalid in [
        None,
        Some(CompletedEntry {
            id: Uuid::new_v4().to_string(),
            ..entry()
        }),
        Some(CompletedEntry {
            modified_at: None,
            ..entry()
        }),
    ] {
        assert!(
            complete(&pool, &job, "notes.md", |done| done.entry = invalid)
                .await
                .is_err()
        );
    }
    for _ in 0..2 {
        complete(&pool, &job, "notes.md", |done| done.entry = Some(entry()))
            .await
            .unwrap();
    }
    let status = status_for(&pool, "s", "save", "bot", "chat").await.unwrap();
    assert_eq!(status["state"], "completed");
    assert_eq!(status["modifiedAt"], SAVED);
    let receipts:Vec<(String,String)>=sqlx::query_as("SELECT local_id,modified_at FROM task_artifact_results
        WHERE task_id='t' AND revision=1 AND path='notes.md' AND region='intro' AND operation_id='save'")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(receipts, vec![(FILE.to_owned(), SAVED.to_owned())]);
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(status_for(&pool, "s", "save", "bot", "chat").await.is_err());
    assert!(
        complete(&pool, &job, "notes.md", |done| done.entry = Some(entry()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn revoked_region_blocks_renewal_and_completion_without_updating_the_catalog() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    edit(&pool, "save", scope()).await.unwrap();
    let job = claim(&pool, true).await;
    assert_eq!(job["path"], "notes.md");
    sqlx::query("DELETE FROM task_artifact_access")
        .execute(&pool)
        .await
        .unwrap();
    assert!(execute(&pool, "s", request("renew", Some(&job)))
        .await
        .is_err());
    assert!(
        complete(&pool, &job, "notes.md", |done| done.entry = Some(entry()))
            .await
            .is_err()
    );
    let state:(String,i64)=sqlx::query_as("SELECT modified_at,(SELECT COUNT(*) FROM task_artifact_results) FROM space_local_entries WHERE path='notes.md'").fetch_one(&pool).await.unwrap();
    assert_eq!(state, ("rev".to_owned(), 0));
}

#[tokio::test]
async fn only_live_ancestors_of_an_absent_task_output_can_be_created() {
    let (_temp, pool) = linked().await;
    let grant = rushdino_common::digest::sha256_hex("device-token");
    sqlx::query(
        "INSERT INTO task_artifact_access(task_id,revision,path,region,local_id,grant_hash)
        VALUES ('t',1,'a_b/sub/report.md','','',?)",
    )
    .bind(&grant)
    .execute(&pool)
    .await
    .unwrap();
    let folder_id = Uuid::new_v4().to_string();
    let mkdir = |path: &'static str| {
        save_file(
            &pool,
            "s",
            path,
            path,
            Creation::Template("folder"),
            "bot",
            "chat",
            EditScope {
                expected_grant: Some(ArtifactGrant {
                    owner: "space",
                    device: grant.clone(),
                    parent: path.contains('/').then(|| folder_id.clone()),
                }),
                run: Some("run".into()),
                ..Default::default()
            },
        )
    };
    assert!(mkdir("a").await.is_err());
    assert!(mkdir("axb").await.is_err());
    mkdir("a_b").await.unwrap();
    let job = claim(&pool, true).await;
    assert_eq!(job["path"], "a_b");
    let mut done = request("complete", Some(&job));
    done.result = Some("a_b".into());
    done.entry = Some(CompletedEntry {
        id: folder_id.clone(),
        path: "a_b".into(),
        kind: super::super::kinds::FileKind::Folder,
        size: None,
        modified_at: Some(SAVED.into()),
    });
    let _ = execute(&pool, "s", done).await.unwrap();
    mkdir("a_b/sub").await.unwrap();
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(claim(&pool, true).await.is_null());
    assert_eq!(
        status_for(&pool, "s", "a_b/sub", "bot", "chat")
            .await
            .unwrap()["state"],
        "invalidated"
    );
}

#[tokio::test]
async fn artifact_retries_join_a_pending_write_and_never_follow_a_relink() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let create = |op: &'static str, content: &'static str| {
        save_file(
            &pool,
            "s",
            "new.md",
            op,
            Creation::Text {
                content: content.into(),
                revision: None,
            },
            "bot",
            "chat",
            EditScope {
                expected_grant: Some(ArtifactGrant {
                    owner: "space",
                    device: rushdino_common::digest::sha256_hex("device-token"),
                    parent: None,
                }),
                ..Default::default()
            },
        )
    };
    let (first, retry) = tokio::join!(create("first", "abc"), create("second", "abc"));
    let first = first.unwrap();
    assert_eq!(first, retry.unwrap());
    assert!(create("third", "changed").await.is_err());
    sqlx::query("UPDATE space_local_grants SET token_hash='new'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(create("fourth", "abc").await.is_err());
    forget(first["id"].as_str().unwrap());
}

#[tokio::test]
async fn replacing_a_parent_invalidates_waiting_and_claimed_creates() {
    let (_temp, pool) = linked().await;
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind) VALUES ('s','original','QA','folder')")
        .execute(&pool).await.unwrap();
    for path in ["QA/a.md", "QA/b.md"] {
        enqueue_create(
            &pool,
            "s",
            path,
            path,
            Creation::Template("doc"),
            "bot",
            "chat",
        )
        .await
        .unwrap();
    }
    let job = claim(&pool, true).await;
    assert_eq!(job["parentLocalId"], "original");
    sqlx::query("UPDATE space_local_entries SET path='Archive' WHERE local_id='original'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind) VALUES ('s','replacement','QA','folder')")
        .execute(&pool).await.unwrap();
    assert!(execute(&pool, "s", request("renew", Some(&job)))
        .await
        .is_err());
    assert!(complete(&pool, &job, job["path"].as_str().unwrap(), |_| {})
        .await
        .is_err());
    assert!(claim(&pool, true).await.is_null());
    for path in ["QA/a.md", "QA/b.md"] {
        assert_eq!(
            status_for(&pool, "s", path, "bot", "chat").await.unwrap()["state"],
            "invalidated"
        );
    }
}

#[tokio::test]
async fn concurrent_chats_can_confirm_only_the_same_folder_identity() {
    let (_temp, pool) = linked().await;
    for chat in ["one", "two", "stale"] {
        enqueue_create(
            &pool,
            "s",
            "QA",
            chat,
            Creation::Template("folder"),
            "bot",
            chat,
        )
        .await
        .unwrap();
    }
    let shared = Uuid::new_v4().to_string();
    for id in [shared.clone(), shared.clone(), Uuid::new_v4().to_string()] {
        let job = claim(&pool, true).await;
        let result = complete(&pool, &job, "QA", |done| {
            done.entry = Some(CompletedEntry {
                id: id.clone(),
                path: "QA".into(),
                kind: super::super::kinds::FileKind::Folder,
                size: None,
                modified_at: Some(SAVED.into()),
            })
        })
        .await;
        assert_eq!(result.is_ok(), id == shared);
    }
    let current: String =
        sqlx::query_scalar("SELECT local_id FROM space_local_entries WHERE path='QA'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(current, shared);
}
