use super::*;

use std::sync::Arc;

use rushdino_common::db;

async fn local_tool() -> (SpaceTool, String, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("runtime");
    std::fs::create_dir(&data_dir).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&data_dir.join("data.db"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool.clone(), data_dir);
    let id = store.personal().await.unwrap().id;
    sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('c1', 'Chat', 'test', '2026-01-01', '2026-01-01')").execute(pool.as_ref()).await.unwrap();
    (SpaceTool::new(store), id, home)
}

fn args(action: SpaceAction, space_id: &str) -> SpaceArgs {
    SpaceArgs {
        action,
        space_id: Some(space_id.to_owned()),
        path: None,
        content: None,
        expected_modified_at: None,
        parent: None,
        name: None,
        kind: None,
        operation_id: None,
    }
}

fn default_space() -> SpaceArgs {
    serde_json::from_value(json!({"action": "default_space"})).unwrap()
}

#[tokio::test]
async fn a_chat_without_a_destination_uses_the_personal_space_by_identity() {
    let (tool, id, home) = local_tool().await;
    let ctx = ToolContext::default();
    let first = tool.call(&ctx, default_space()).await.unwrap();
    assert_eq!(first["space"]["id"], id);
    assert!(tool
        .call(&ctx, args(SpaceAction::ListFiles, "other"))
        .await
        .is_err());
    assert!(!home.path().join("runtime/space-files").exists());
}

#[tokio::test]
async fn local_check_is_durable_idempotent_and_cancellable() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind("grant")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?,?,?,?,?,?)")
        .bind(&space).bind("entry").bind("footage.mov").bind("footage").bind(42_i64).bind("rev1").execute(pool).await.unwrap();
    let ctx = ToolContext::default();
    let request = || SpaceArgs {
        path: Some("footage.mov".into()),
        operation_id: Some("op1".into()),
        ..args(SpaceAction::EnqueueLocalCheck, &space)
    };
    let first = tool.call(&ctx, request()).await.unwrap();
    assert_eq!(first["state"], "waiting_for_device");
    assert_eq!(first["size"], 42);
    assert_eq!(tool.call(&ctx, request()).await.unwrap()["id"], first["id"]);
    let cancelled = tool
        .call(
            &ctx,
            SpaceArgs {
                operation_id: Some("op1".into()),
                ..args(SpaceAction::CancelLocalJob, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    sqlx::query("UPDATE space_local_entries SET modified_at='rev2' WHERE space_id=?")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    assert!(tool.call(&ctx, request()).await.is_err());
}

#[tokio::test]
async fn local_check_rejects_background_work_and_invalidates_revoked_grants() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind("grant")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?,?,?,?,?,?)")
        .bind(&space).bind("entry").bind("file.txt").bind("text").bind(5_i64).bind("rev").execute(pool).await.unwrap();
    let request = || SpaceArgs {
        path: Some("file.txt".into()),
        operation_id: Some("op".into()),
        ..args(SpaceAction::EnqueueLocalCheck, &space)
    };
    let background = ToolContext {
        turn: rushdino_agent::caller::Turn::Background,
        ..Default::default()
    };
    assert!(tool.call(&background, request()).await.is_err());
    let ctx = ToolContext::default();
    tool.call(&ctx, request()).await.unwrap();
    sqlx::query("DELETE FROM space_local_grants WHERE space_id=?")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let status = tool
        .call(
            &ctx,
            SpaceArgs {
                operation_id: Some("op".into()),
                ..args(SpaceAction::LocalJobStatus, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(status["state"], "invalidated");
}

#[tokio::test]
async fn linked_content_uses_active_link_and_same_bot_chat() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?, 'test')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'a','brief.txt','text',7,'rev')")
        .bind(&space).execute(pool).await.unwrap();
    let ctx = ToolContext {
        conversation_id: Some("a".into()),
        ..Default::default()
    };
    let request = |action| SpaceArgs {
        path: Some("brief.txt".into()),
        operation_id: Some("read1".into()),
        ..args(action, &space)
    };
    let queued = tool
        .call(&ctx, request(SpaceAction::EnqueueLocalRead))
        .await
        .unwrap();
    assert_eq!(queued["state"], "waiting_for_device");
    let other = ToolContext {
        conversation_id: Some("b".into()),
        ..Default::default()
    };
    assert!(tool
        .call(&other, request(SpaceAction::LocalJobStatus))
        .await
        .is_err());
    assert!(tool
        .call(&other, request(SpaceAction::CancelLocalJob))
        .await
        .is_err());
    assert_eq!(
        tool.call(&ctx, request(SpaceAction::CancelLocalJob))
            .await
            .unwrap()["state"],
        "cancelled"
    );
}

#[tokio::test]
async fn projects_and_notes_are_queued_only_on_desktop() {
    let (tool, space, home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_catalogs(space_id,device_name,last_seen) VALUES (?, 'Mac',datetime('now'))")
        .bind(&space).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?, 'test')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let ctx = ToolContext {
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let create = |kind| SpaceArgs {
        kind: Some(kind),
        name: Some("Demo".into()),
        ..args(SpaceAction::CreateFile, &space)
    };
    for (kind, ext) in [
        (NewFileKind::Song, "song"),
        (NewFileKind::Video, "rdvideo"),
        (NewFileKind::Canvas, "canvas"),
    ] {
        let job = tool.call(&ctx, create(kind)).await.unwrap();
        assert_eq!(job["path"], format!("Demo.{ext}"));
        assert_eq!(job["space_id"], space);
        assert_eq!(job["link"], format!("rushdino://space/{space}/Demo.{ext}"));
        assert_eq!(job["state"], "waiting_for_device");
        let status = tool
            .call(
                &ctx,
                SpaceArgs {
                    operation_id: Some(job["operation_id"].as_str().unwrap().to_owned()),
                    ..args(SpaceAction::LocalJobStatus, &space)
                },
            )
            .await
            .unwrap();
        assert_eq!(status["id"], job["id"]);
        assert_eq!(status["space_id"], space);
        assert_eq!(
            status["link"],
            format!("rushdino://space/{space}/Demo.{ext}")
        );
        assert!(!home.path().join(format!("Album/Demo.{ext}")).exists());
    }
    let folder = tool
        .call(
            &ctx,
            SpaceArgs {
                parent: Some("".into()),
                name: Some("Cuts".into()),
                ..args(SpaceAction::CreateFolder, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(folder["path"], "Cuts");
    assert_eq!(folder["space_id"], space);
    assert!(folder.get("link").is_none());
    let doc = tool.call(&ctx, create(NewFileKind::Doc)).await.unwrap();
    assert_eq!(doc["path"], "Demo.md");
    assert_eq!(doc["space_id"], space);
    assert_eq!(doc["link"], format!("rushdino://space/{space}/Demo.md"));
    let written = tool
        .call(
            &ctx,
            SpaceArgs {
                path: Some("VAI-1.3.md".into()),
                content: Some("# VAI 1.3\n".into()),
                ..args(SpaceAction::WriteFile, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(written["path"], "VAI-1.3.md");
    assert_eq!(written["space_id"], space);
    assert_eq!(
        written["link"],
        format!("rushdino://space/{space}/VAI-1.3.md")
    );
    assert!(!home.path().join("runtime/space-files").exists());
    sqlx::query("DELETE FROM space_local_grants WHERE space_id=?")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    assert!(tool.call(&ctx, create(NewFileKind::Song)).await.is_err());
    assert!(!home.path().join("Album/Demo.song").exists());
}
