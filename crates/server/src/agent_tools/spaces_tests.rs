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
        query: None,
        cursor: None,
        content: None,
        edits: None,
        file_id: None,
        region_id: None,
        region_hash: None,
        base_revision: None,
        cells: None,
        to: None,
        offset: None,
        limit: None,
        width: None,
        height: None,
        top: None,
        page: None,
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
        .call(&ctx, args(SpaceAction::List, "other"))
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
    assert_eq!(tool.call(&ctx, request()).await.unwrap(), first);
    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_local_jobs")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(jobs, 1);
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
        turn: rushdino_agent::caller::TurnAuthority::Background,
        actor_id: "main".into(),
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
                kind: Some(Kind::Doc),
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
        actor_id: "main".into(),
        conversation_id: Some("a".into()),
        ..Default::default()
    };
    let request = |action| SpaceArgs {
        path: Some("brief.txt".into()),
        operation_id: Some("read1".into()),
        ..args(action, &space)
    };
    let queued = tool
        .call(&ctx, request(SpaceAction::ReadFile))
        .await
        .unwrap();
    assert_eq!(queued["state"], "waiting_for_device");
    let other = ToolContext {
        actor_id: "main".into(),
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
        actor_id: "main".into(),
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let create = |kind| SpaceArgs {
        kind: Some(kind),
        name: Some("Demo".into()),
        ..args(SpaceAction::CreateFile, &space)
    };
    for (kind, ext) in [
        (Kind::Song, "song"),
        (Kind::Video, "rdvideo"),
        (Kind::Canvas, "canvas"),
    ] {
        let job = tool.call(&ctx, create(kind)).await.unwrap();
        assert_eq!(job["path"], format!("Demo.{ext}"));
        assert_eq!(job["space_id"], space);
        assert!(job.get("link").is_none());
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
        // A second id beside it is the one bots ask with, and no job has that name.
        assert_eq!(status["operation_id"], job["operation_id"]);
        assert!(job.get("id").is_none() && status.get("id").is_none());
        assert_eq!(status["space_id"], space);
        assert!(status.get("link").is_none());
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
    let by_path = tool
        .call(
            &ctx,
            SpaceArgs {
                path: Some("Rough cuts/".into()),
                ..args(SpaceAction::CreateFolder, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(by_path["path"], "Rough cuts");
    let doc = tool.call(&ctx, create(Kind::Doc)).await.unwrap();
    assert_eq!(doc["path"], "Demo.md");
    assert_eq!(doc["space_id"], space);
    assert!(doc.get("link").is_none());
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
    assert!(written.get("link").is_none());
    assert!(!home.path().join("runtime/space-files").exists());
    sqlx::query("DELETE FROM space_local_grants WHERE space_id=?")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    assert!(tool.call(&ctx, create(Kind::Song)).await.is_err());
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
        if bad != "available" {
            assert!(render_job.get("link").is_none());
        }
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
    assert_eq!(
        create_same["link"],
        format!("rushdino://space/{space}/a.md")
    );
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
            kind: Some(Kind::Doc),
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
        actor_id: "main".into(),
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
        actor_id: "main".into(),
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    web_ctx.source_reads.record_outside("web_fetch");
    assert!(tool
        .call(&web_ctx, args(SpaceAction::List, &space))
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
        "list",
        "search",
        "read_file",
        "enqueue_local_check",
        "local_job_status",
    ] {
        let a = json!({"action": ro});
        assert!(TypedTool::concurrency_safe_for_args(&tool, &a), "{ro}");
        assert!(TypedTool::allows_read_only(&tool, &a), "{ro}");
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
        assert!(!TypedTool::allows_read_only(&tool, &a), "{rw}");
        assert!(TypedTool::blocks_provisional_routine(&tool, &a), "{rw}");
        assert!(!TypedTool::is_status_poll(&tool, &a), "{rw}");
    }

    // Trigger-woken turn blocks both reads and writes.
    let trigger_ctx = ToolContext {
        actor_id: "main".into(),
        conversation_id: Some("trigger-abc".into()),
        ..Default::default()
    };
    trigger_ctx.source_reads.record_outside("trigger:abc");
    assert!(tool
        .call(&trigger_ctx, args(SpaceAction::List, &space))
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
        pool,
        &space,
        "notes.md",
        op_id,
        crate::spaces::local_jobs::Content::Read {
            offset: 0,
            limit: None,
            page: None,
        },
        "main",
        "c1",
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
        actor_id: "main".into(),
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

/// Finishes the only waiting job the way the desktop would.
async fn answer(tool: &SpaceTool, space: &str, result: &str, more: Value) {
    let pool = tool.store.pool();
    let handle = |body: Value| crate::spaces::local_jobs::handle_for_test(pool, space, body);
    let job = handle(json!({
        "action":"claim","token":"device-token","botAccess":true,"supportsCreate":true,"supportsLook":true,"supportsFiles":true
    }))
    .await
    .unwrap()["job"]
        .clone();
    let mut done = json!({
        "action":"complete","token":"device-token","jobId":job["id"],"leaseId":job["leaseId"],"result":result
    });
    for (key, value) in more.as_object().unwrap() {
        done[key] = value.clone();
    }
    handle(done).await.unwrap();
}

#[tokio::test]
async fn a_bot_sees_the_page_it_asked_for_and_what_failed_in_it() {
    use base64::Engine as _;
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind(rushdino_common::digest::sha256_hex("device-token"))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'p','plan.html','text',10,'rev')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let ctx = ToolContext {
        actor_id: "main".into(),
        conversation_id: Some("c1".into()),
        tool_image: Some(Arc::default()),
        ..Default::default()
    };
    let ask = |operation: &str, wait| SpaceArgs {
        path: Some("plan.html".into()),
        operation_id: Some(operation.into()),
        wait_ms: Some(wait),
        ..args(SpaceAction::ViewPage, &space)
    };
    // The desktop has not answered: the bot is told how to go on, and shown nothing.
    let waiting = tool.call(&ctx, ask("see", 0)).await.unwrap();
    assert_eq!(waiting["state"], "waiting_for_device");
    assert!(waiting["reason"].as_str().unwrap().contains("operation_id"));
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 6, image::Rgb([200, 30, 30]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let picture = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let look = json!({"look":{"picture":picture,"pageHeight":2400,"problems":["d3 is not defined (line 3)"]}});
    answer(&tool, &space, "seen", look).await;
    let seen = tool.call(&ctx, ask("see", 1000)).await.unwrap();
    assert_eq!(seen["result"], "seen");
    assert_eq!(seen["page_height"], 2400);
    assert_eq!(seen["picture"]["attached"], true);
    assert!(seen["problems"][0]
        .as_str()
        .unwrap()
        .contains("d3 is not defined"));
    assert!(!seen.to_string().contains(&picture));
    let shown = ctx.tool_image.as_ref().unwrap().get().unwrap();
    assert_eq!((shown.width, shown.height), (8, 6));

    tool.call(&ctx, ask("other", 0)).await.unwrap();
    answer(&tool, &space, "unsupported", json!({})).await;
    let unseen = tool.call(&ctx, ask("other", 1000)).await.unwrap();
    assert!(unseen["reason"].as_str().unwrap().contains("have not seen"));
    assert!(tool
        .call(
            &ctx,
            SpaceArgs {
                width: Some(100),
                ..ask("small", 0)
            }
        )
        .await
        .is_err());
}

// Failure cases: a PDF's page is cut in half, a bot saves text over a contract, or makes an empty
// "report.docx" that nothing opens.
#[tokio::test]
async fn a_pdf_is_seen_by_page_and_documents_are_never_written() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind(rushdino_common::digest::sha256_hex("device-token"))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'p','Contract.PDF','pdf',90000,'rev')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let ctx = ToolContext {
        actor_id: "main".into(),
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let ask = |action, page| SpaceArgs {
        path: Some("Contract.PDF".into()),
        page: Some(page),
        wait_ms: Some(0),
        ..args(action, &space)
    };
    tool.call(&ctx, ask(SpaceAction::ViewPage, 3))
        .await
        .unwrap();
    tool.call(&ctx, ask(SpaceAction::ReadFile, 3))
        .await
        .unwrap();
    let requests: Vec<String> =
        sqlx::query_scalar("SELECT request FROM space_local_jobs ORDER BY kind")
            .fetch_all(pool)
            .await
            .unwrap();
    let requests: Vec<Value> = requests
        .iter()
        .map(|request| serde_json::from_str(request).unwrap())
        .collect();
    assert_eq!(
        requests,
        [
            json!({"width":1280,"height":1920,"top":0,"page":3}),
            json!({"offset":0,"limit":null,"page":3}),
        ]
    );
    assert!(tool
        .call(&ctx, ask(SpaceAction::ReadFile, 0))
        .await
        .is_err());

    let write = SpaceArgs {
        path: Some("Contract.PDF".into()),
        content: Some("new terms".into()),
        expected_modified_at: Some("rev".into()),
        ..args(SpaceAction::WriteFile, &space)
    };
    let edit = SpaceArgs {
        path: Some("Contract.PDF".into()),
        edits: Some(vec![TextEdit {
            old_text: "a".into(),
            new_text: "b".into(),
            replace_all: false,
        }]),
        ..args(SpaceAction::EditFile, &space)
    };
    let make = SpaceArgs {
        name: Some("report.docx".into()),
        kind: Some(Kind::File),
        ..args(SpaceAction::CreateFile, &space)
    };
    let cells = SpaceArgs {
        path: Some("Contract.PDF".into()),
        cells: Some(Vec::new()),
        ..args(SpaceAction::EditFile, &space)
    };
    for (change, why) in [
        (write, "copy_file"),
        (edit, "cannot be changed"),
        (make, "Markdown"),
        (cells, ".xlsx"),
    ] {
        let refused = tool.call(&ctx, change).await.unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
    }
}

// Failure cases: a bot links to a file that is no longer there, or cannot name its new place.
#[tokio::test]
async fn a_moved_file_is_linked_where_it_is_and_a_deleted_one_not_at_all() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind(rushdino_common::digest::sha256_hex("device-token"))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'p','plan.md','doc',90,'rev')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let ctx = ToolContext {
        actor_id: "main".into(),
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let missing = SpaceArgs {
        path: Some("plan.md".into()),
        ..args(SpaceAction::MoveFile, &space)
    };
    assert!(tool.call(&ctx, missing).await.is_err());
    for (action, to, link) in [
        (SpaceAction::MoveFile, Some("week.md"), Some("week.md")),
        (SpaceAction::DeleteFile, None, None),
    ] {
        let asked = SpaceArgs {
            path: Some("plan.md".into()),
            to: to.map(Into::into),
            ..args(action, &space)
        };
        let job = tool.call(&ctx, asked).await.unwrap();
        assert!(job.get("link").is_none());
        answer(&tool, &space, to.unwrap_or("plan.md"), json!({})).await;
        let status = SpaceArgs {
            operation_id: job["operation_id"].as_str().map(Into::into),
            ..args(SpaceAction::LocalJobStatus, &space)
        };
        let done = tool.call(&ctx, status).await.unwrap();
        assert_eq!(done["state"], "completed");
        let shown = done["link"]
            .as_str()
            .map(|link| link.rsplit('/').next().unwrap());
        assert_eq!(shown, link);
    }
}

#[tokio::test]
async fn a_long_read_tells_the_bot_where_to_go_on() {
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind(rushdino_common::digest::sha256_hex("device-token"))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'p','plan.html','text',90000,'rev')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let ctx = ToolContext {
        actor_id: "main".into(),
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let read = |offset, operation: &str| SpaceArgs {
        path: Some("plan.html".into()),
        offset: Some(offset),
        operation_id: Some(operation.into()),
        ..args(SpaceAction::ReadFile, &space)
    };
    for (offset, to, next) in [(0, 500, json!(500)), (500, 800, Value::Null)] {
        let operation = format!("read-{offset}");
        tool.call(&ctx, read(offset, &operation)).await.unwrap();
        answer(
            &tool,
            &space,
            "text:<p>",
            json!({"lines":{"from":offset + 1,"to":to,"total":800},"values":"E2 = 12\n"}),
        )
        .await;
        let status = tool
            .call(
                &ctx,
                SpaceArgs {
                    operation_id: Some(operation),
                    ..args(SpaceAction::LocalJobStatus, &space)
                },
            )
            .await
            .unwrap();
        assert_eq!(status["lines"]["next_offset"], next);
        // What formulas give is the file's own word, like the rest of it.
        let values = status["values"].as_str().unwrap();
        assert!(values.contains("E2 = 12") && values.len() > "E2 = 12\n".len());
    }
}

#[tokio::test]
async fn direct_save_returns_a_fast_device_receipt_without_a_second_tool_call() {
    use rushdino_agent::{caller::TurnAuthority, runtime_context::RunTrigger};
    let (tool, space, _home) = local_tool().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?, 'test')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    let mut ctx = ToolContext {
        actor_id: "writer".into(),
        conversation_id: Some("c1".into()),
        run_id: Some("direct-save".into()),
        desktop_turn: true,
        turn: TurnAuthority::Operator,
        trigger: RunTrigger::UserMessage,
        ..Default::default()
    };
    let input = SpaceArgs {
        path: Some("draft.md".into()),
        content: Some("hello".into()),
        operation_id: Some("direct-write".into()),
        ..args(SpaceAction::WriteFile, &space)
    };
    let device = async {
        loop {
            let found = sqlx::query("UPDATE space_local_jobs SET state='completed',result=path WHERE operation_id='direct-write' AND origin_run_id='direct-save'")
                .execute(pool).await.unwrap();
            if found.rows_affected() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let (receipt, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(tool.call(&ctx, input), device)
    })
    .await
    .unwrap();
    let receipt = receipt.unwrap();
    assert_eq!(receipt["state"], "completed");
    assert_eq!(receipt["link"], space_file_link(&space, "draft.md"));
    ctx.trigger = RunTrigger::Routine;
    assert!(direct_save_run(&ctx).is_none());
    ctx.trigger = RunTrigger::UserMessage;
    ctx.desktop_turn = false;
    assert!(direct_save_run(&ctx).is_none());
}

#[tokio::test]
async fn browse_pages_are_compact_scoped_and_distinct_from_catalog_truncation() {
    let (tool, space, _home) = local_tool().await;
    let ctx = ToolContext::default();
    let pool = tool.store.pool();
    let root = || args(SpaceAction::List, &space);
    let unlinked = tool.call(&ctx, root()).await.unwrap();
    assert_eq!(unlinked["linked"], false);
    assert_eq!(unlinked["items"], json!([]));

    sqlx::query("INSERT INTO space_local_catalogs(space_id,device_name,last_seen,truncated) VALUES (?, 'Desktop','2026-12-20T12:00:00Z',1)")
        .bind(&space).execute(pool).await.unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<21)
        INSERT INTO space_local_entries(space_id,local_id,path,kind)
        SELECT ?, i, printf('file%02d.md',i),'doc' FROM n",
    )
    .bind(&space)
    .execute(pool)
    .await
    .unwrap();
    for (path, kind, active) in [
        ("work", "folder", true),
        ("work/Đề cương.md", "doc", true),
        ("work/Đề cương.txt", "code", true),
        ("work/Đề cương cũ.md", "doc", false),
        ("work2", "folder", true),
        ("work2/Đề cương.md", "doc", true),
        ("work2/ΟΣΑ.md", "doc", true),
    ] {
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,active) VALUES (?,?,?,?,?)")
            .bind(&space).bind(path).bind(path).bind(kind).bind(active).execute(pool).await.unwrap();
    }

    let first = tool.call(&ctx, root()).await.unwrap();
    assert_eq!(first["items"].as_array().unwrap().len(), 20);
    assert_eq!(first["next_cursor"], "file20.md");
    assert_eq!(first["needs_relink"], true);
    assert_eq!(first["last_seen"], "2026-12-20T12:00:00Z");
    let last = tool
        .call(
            &ctx,
            SpaceArgs {
                cursor: first["next_cursor"].as_str().map(str::to_owned),
                ..root()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        last["items"],
        json!([
            {"path":"file21.md","kind":"doc"},
            {"path":"work","kind":"folder"},
            {"path":"work2","kind":"folder"},
        ])
    );
    assert!(last["next_cursor"].is_null());
    assert_eq!(last["truncated"], true);

    for query in ["ΟΣ", "ος", "οσ"] {
        let page = tool
            .call(
                &ctx,
                SpaceArgs {
                    query: Some(query.into()),
                    ..args(SpaceAction::Search, &space)
                },
            )
            .await
            .unwrap();
        assert_eq!(page["items"], json!([{"path":"work2/ΟΣΑ.md","kind":"doc"}]));
    }
    let search = |cursor| SpaceArgs {
        query: Some("ĐỀ".into()),
        kind: Some(Kind::Doc),
        limit: Some(1),
        cursor,
        ..args(SpaceAction::Search, &space)
    };
    let page = tool.call(&ctx, search(None)).await.unwrap();
    assert_eq!(page["next_cursor"], "work/Đề cương.md");
    let page = tool
        .call(&ctx, search(Some("work/Đề cương.md".into())))
        .await
        .unwrap();
    assert_eq!(
        page["items"],
        json!([{"path":"work2/Đề cương.md","kind":"doc"}])
    );
    assert!(page["next_cursor"].is_null());
    let scoped = tool
        .call(
            &ctx,
            serde_json::from_value(json!({
                "action":"search","path":"work","kind":"text"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        scoped["items"],
        json!([{"path":"work/Đề cương.txt","kind":"text"}])
    );
    let children = tool
        .call(
            &ctx,
            SpaceArgs {
                path: Some("work/".into()),
                ..root()
            },
        )
        .await
        .unwrap();
    assert_eq!(children["items"].as_array().unwrap().len(), 2);
    assert!(serde_json::from_value::<SpaceArgs>(json!({"action":"list_files"})).is_err());
    for invalid in [
        json!({"action":"list","limit":0}),
        json!({"action":"list","limit":51}),
        json!({"action":"list","path":"../work"}),
        json!({"action":"list","path":"work","cursor":"work2/a"}),
        json!({"action":"list","path":"file01.md"}),
        json!({"action":"search","query":" "}),
        json!({"action":"search","path":".git","query":"data"}),
    ] {
        assert!(tool
            .call(&ctx, serde_json::from_value(invalid).unwrap())
            .await
            .is_err());
    }
    let denied = ToolContext {
        channel_group: true,
        ..Default::default()
    };
    assert!(tool.call(&denied, search(None)).await.is_err());
}
