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
        wait_ms: None,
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
    assert_eq!(first["operation_id"], "op1");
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
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    // Background turns may use read-only actions, but never mutating ones.
    assert!(tool.call(&background, request()).await.is_ok());
    assert!(tool
        .call(
            &background,
            SpaceArgs {
                operation_id: Some("op".into()),
                ..args(SpaceAction::LocalJobStatus, &space)
            },
        )
        .await
        .is_ok());
    assert!(tool
        .call(
            &background,
            SpaceArgs {
                operation_id: Some("op".into()),
                ..args(SpaceAction::CancelLocalJob, &space)
            },
        )
        .await
        .is_err());
    assert!(tool
        .call(
            &background,
            SpaceArgs {
                path: Some("file.txt".into()),
                content: Some("x".into()),
                ..args(SpaceAction::WriteFile, &space)
            },
        )
        .await
        .is_err());
    assert!(tool
        .call(
            &background,
            SpaceArgs {
                name: Some("New".into()),
                kind: Some(NewFileKind::Doc),
                ..args(SpaceAction::CreateFile, &space)
            },
        )
        .await
        .is_err());
    assert!(tool
        .call(
            &background,
            SpaceArgs {
                name: Some("Folder".into()),
                ..args(SpaceAction::CreateFolder, &space)
            },
        )
        .await
        .is_err());
    let ctx = ToolContext::default();
    let _ = tool.call(&ctx, request()).await.unwrap();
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

#[tokio::test]
async fn offered_and_result_link_enforce_strict_guards() {
    let (tool, space, _home) = local_tool().await;
    assert!(tool.offered(&ToolContext::default()));
    assert!(!tool.offered(&ToolContext {
        telegram_card_dm_id: Some("dm".into()),
        ..Default::default()
    }));
    assert!(!tool.offered(&ToolContext {
        channel_receipt_id: Some("rcpt".into()),
        ..Default::default()
    }));
    assert!(!tool.offered(&ToolContext {
        channel_group: true,
        ..Default::default()
    }));
    assert!(!tool.offered(&ToolContext {
        space_binding: rushdino_agent::SpaceBinding::legacy_pinned("m-space", "/tmp/space"),
        ..Default::default()
    }));
    assert!(tool
        .call(
            &ToolContext {
                channel_group: true,
                ..Default::default()
            },
            default_space(),
        )
        .await
        .is_err());

    let mut read_job =
        json!({"kind":"read","path":"notes.md","state":"completed","result":"text:hello"});
    attach_space_link(&space, &mut read_job, true);
    assert!(read_job.get("resultLink").is_none());

    for bad in ["available", "failed", "changed", "unavailable"] {
        let mut check_job =
            json!({"kind":"check","path":"notes.md","state":"completed","result":bad});
        attach_space_link(&space, &mut check_job, true);
        assert!(check_job.get("resultLink").is_none());
        let mut render_job =
            json!({"kind":"render","path":"v.rdvideo","state":"completed","result":bad});
        attach_space_link(&space, &mut render_job, true);
        assert!(render_job.get("resultLink").is_none());
    }

    let mut render_ok =
        json!({"kind":"render","path":"v.rdvideo","state":"completed","result":"Render-1.mp4"});
    attach_space_link(&space, &mut render_ok, true);
    assert_eq!(
        render_ok["resultLink"],
        format!("rushdino://space/{space}/Render-1.mp4")
    );

    let mut create_same =
        json!({"kind":"create","path":"a.md","state":"completed","result":"a.md"});
    attach_space_link(&space, &mut create_same, true);
    assert!(create_same.get("resultLink").is_none());

    let mut create_new =
        json!({"kind":"create","path":"a.md","state":"completed","result":"a 2.md"});
    attach_space_link(&space, &mut create_new, true);
    assert_eq!(
        create_new["resultLink"],
        format!("rushdino://space/{space}/a%202.md")
    );
}

#[tokio::test]
async fn taint_trigger_spotlight_and_empty_chat_guards_work() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?, 'grant')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'f1','notes.md','doc',5,'rev')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();

    // Empty conversation_id on WriteFile / CreateFolder / CreateFile fails with clear error.
    let no_chat = ToolContext::default();
    for a in [
        SpaceArgs {
            path: Some("new.md".into()),
            content: Some("hi".into()),
            ..args(SpaceAction::WriteFile, &space)
        },
        SpaceArgs {
            name: Some("Dir".into()),
            ..args(SpaceAction::CreateFolder, &space)
        },
        SpaceArgs {
            name: Some("Doc".into()),
            kind: Some(NewFileKind::Doc),
            ..args(SpaceAction::CreateFile, &space)
        },
    ] {
        let err = tool.call(&no_chat, a).await.unwrap_err();
        assert!(
            err.to_string().contains("Local content requires a chat"),
            "{err}"
        );
    }

    // Spotlight text: read result and record_outside("space").
    let chat_ctx = ToolContext {
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let mut job =
        json!({"kind":"read","path":"notes.md","state":"completed","result":"text:secret body"});
    spotlight_read_result(&chat_ctx, &mut job);
    assert_eq!(chat_ctx.source_reads.outside(), vec!["space".to_owned()]);
    assert!(job["result"]
        .as_str()
        .unwrap()
        .contains("<outside-content source=\"space\""));

    // Normal Space read -> write is allowed.
    let write_ok = tool
        .call(
            &chat_ctx,
            SpaceArgs {
                path: Some("out.md".into()),
                content: Some("ok".into()),
                ..args(SpaceAction::WriteFile, &space)
            },
        )
        .await;
    assert!(write_ok.is_ok(), "{write_ok:?}");

    // Interactive desktop turn carrying web research may read and update My Space.
    let web_ctx = ToolContext {
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    web_ctx.source_reads.record_outside("web_fetch");
    assert!(tool
        .call(&web_ctx, args(SpaceAction::ListFiles, &space))
        .await
        .is_ok());
    assert!(tool
        .call(
            &web_ctx,
            SpaceArgs {
                path: Some("researched.md".into()),
                content: Some("updated from web".into()),
                ..args(SpaceAction::WriteFile, &space)
            },
        )
        .await
        .is_ok());

    // Declarative tool capabilities match every SpaceAction variant cleanly.
    for ro in [
        "list_spaces",
        "default_space",
        "list_files",
        "read_file",
        "enqueue_local_read",
        "enqueue_local_check",
        "local_job_status",
    ] {
        let a = json!({"action": ro});
        assert!(TypedTool::concurrency_safe_for_args(&tool, &a), "{ro}");
        assert!(TypedTool::allows_in_read_only_subagent(&tool, &a), "{ro}");
        assert!(!TypedTool::blocks_provisional_routine(&tool, &a), "{ro}");
        assert_eq!(
            TypedTool::is_status_poll(&tool, &a),
            ro == "local_job_status",
            "{ro}"
        );
    }
    for rw in [
        "write_file",
        "create_file",
        "create_folder",
        "enqueue_local_render",
        "cancel_local_job",
    ] {
        let a = json!({"action": rw});
        assert!(!TypedTool::concurrency_safe_for_args(&tool, &a), "{rw}");
        assert!(!TypedTool::allows_in_read_only_subagent(&tool, &a), "{rw}");
        assert!(TypedTool::blocks_provisional_routine(&tool, &a), "{rw}");
        assert!(!TypedTool::is_status_poll(&tool, &a), "{rw}");
    }

    // Trigger-woken turn blocks both reads and writes.
    let trigger_ctx = ToolContext {
        conversation_id: Some("trigger-abc".into()),
        ..Default::default()
    };
    trigger_ctx.source_reads.record_outside("trigger:abc");
    assert!(tool
        .call(&trigger_ctx, args(SpaceAction::ListFiles, &space))
        .await
        .is_err());
    assert!(tool
        .call(
            &trigger_ctx,
            SpaceArgs {
                path: Some("t.md".into()),
                content: Some("no".into()),
                ..args(SpaceAction::WriteFile, &space)
            },
        )
        .await
        .is_err());

    // Completed read retry via operation_id must still spotlight and record_outside("space").
    let op_id = "read-retry-spotlight";
    let queued = crate::spaces::local_jobs::enqueue_content(
        pool, &space, "notes.md", op_id, "read", "main", "c1",
    )
    .await
    .unwrap();
    let job_id = queued["id"].as_str().unwrap();
    sqlx::query(
        "UPDATE space_local_jobs SET state='completed', result='text:retry secret body' WHERE id=?",
    )
    .bind(job_id)
    .execute(pool)
    .await
    .unwrap();
    let retry_ctx = ToolContext {
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let retried = tool
        .call(
            &retry_ctx,
            SpaceArgs {
                path: Some("notes.md".into()),
                operation_id: Some(op_id.into()),
                ..args(SpaceAction::ReadFile, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(retry_ctx.source_reads.outside(), vec!["space".to_owned()]);
    assert!(retried["result"]
        .as_str()
        .unwrap()
        .contains("<outside-content source=\"space\""));
}
