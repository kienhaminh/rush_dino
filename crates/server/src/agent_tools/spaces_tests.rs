use super::*;
use std::path::Path;

use std::sync::Arc;

use rushdino_common::db;

async fn tool_with_two_spaces() -> (SpaceTool, String, String, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("runtime");
    std::fs::create_dir(&data_dir).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&data_dir.join("data.db"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool.clone(), data_dir);
    let mut ids = Vec::new();
    for name in ["Album", "Thesis"] {
        let folder = home.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        ids.push(store.add(folder.to_str().unwrap(), None).await.unwrap().id);
    }
    sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('c1', 'Chat', 'test', '2026-01-01', '2026-01-01')").execute(pool.as_ref()).await.unwrap();
    (SpaceTool::new(store), ids[0].clone(), ids[1].clone(), home)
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
        title: None,
        summary: None,
        url: None,
        operation_id: None,
        manifest_paths: None,
        offset: None,
        limit: None,
        source_path: None,
        clip_indexes: None,
        base_revision: None,
        task_id: None,
        reviewer: None,
        review_id: None,
        decision: None,
        comment: None,
        scope: None,
        edits: None,
        preview_token: None,
    }
}

fn default_space() -> SpaceArgs {
    serde_json::from_value(json!({"action": "default_space"})).unwrap()
}

#[tokio::test]
async fn a_chat_without_a_destination_uses_the_personal_space_by_identity() {
    let (tool, _, _, _home) = tool_with_two_spaces().await;
    let other = tool.store.create("My Space").await.unwrap();
    let ctx = ToolContext::default();
    let first = tool.call(&ctx, default_space()).await.unwrap();
    let id = first["space"]["id"].as_str().unwrap();
    assert_ne!(id, other.id);
    tool.store.rename(id, "Private").await.unwrap();
    let again = tool.call(&ctx, default_space()).await.unwrap();
    assert_eq!(again["space"]["id"], id);
    assert_eq!(again["space"]["name"], "Private");
}

#[tokio::test]
async fn a_home_chat_can_publish_generated_bytes_to_a_chosen_space() {
    let (tool, _, _, home) = tool_with_two_spaces().await;
    let space = tool.store.create("Report").await.unwrap();
    let docs = home.path().join("runtime/documents/images");
    std::fs::create_dir_all(&docs).unwrap();
    let image = docs.join("figure.png");
    let bytes = [0x89, 0x50, 0x4e, 0x47, 0, 0xff];
    std::fs::write(&image, bytes).unwrap();
    let ctx = ToolContext {
        actor_id: "artist".into(),
        ..Default::default()
    };
    let import = |path: &Path| SpaceArgs {
        path: Some(path.to_string_lossy().into_owned()),
        ..args(SpaceAction::ImportArtifact, &space.id)
    };
    let result = tool.call(&ctx, import(&image)).await.unwrap();
    assert_eq!(result["entry"]["last_editor"], "artist");
    assert_eq!(
        std::fs::read(Path::new(&space.path).join("figure.png")).unwrap(),
        bytes
    );
    assert!(tool.call(&ctx, import(&image)).await.is_err());
    let private = home.path().join("runtime/data.db");
    assert!(tool.call(&ctx, import(&private)).await.is_err());
    assert!(!Path::new(&space.path).join("data.db").exists());
}

#[tokio::test]
async fn a_bot_writes_a_file_and_lists_it_as_a_result() {
    let (tool, album, _, _home) = tool_with_two_spaces().await;
    let ctx = ToolContext {
        actor_id: "songwriter".into(),
        conversation_id: Some("c1".into()),
        ..Default::default()
    };
    let made = tool
        .call(
            &ctx,
            SpaceArgs {
                name: Some("Theme".into()),
                kind: Some(NewFileKind::Song),
                ..args(SpaceAction::CreateFile, &album)
            },
        )
        .await
        .unwrap();
    assert_eq!(made["entry"]["path"], "Theme.song");
    let write = |expected: Option<String>| SpaceArgs {
        path: Some("Theme.song".into()),
        content: Some("{\"format\":\"rushdino.song\"}".into()),
        expected_modified_at: expected,
        ..args(SpaceAction::WriteFile, &album)
    };
    // Replacing a file the bot has not read is refused.
    assert!(tool.call(&ctx, write(None)).await.is_err());
    let read = tool
        .call(
            &ctx,
            SpaceArgs {
                path: Some("Theme.song".into()),
                ..args(SpaceAction::ReadFile, &album)
            },
        )
        .await
        .unwrap();
    let modified = read["file"]["modified_at"].as_str().map(str::to_owned);
    tool.call(&ctx, write(modified)).await.unwrap();
    let saved = tool
        .call(
            &ctx,
            SpaceArgs {
                path: Some("Theme.song".into()),
                title: Some("Theme".into()),
                operation_id: Some("theme-delivery".into()),
                ..args(SpaceAction::SaveResult, &album)
            },
        )
        .await
        .unwrap();
    assert_eq!(saved["result"]["bot_id"], "songwriter");
    assert_eq!(saved["result"]["conversation_id"], "c1");
    let other_ctx = ToolContext {
        actor_id: "other".into(),
        conversation_id: Some("c2".into()),
        ..Default::default()
    };
    let hidden = tool
        .call(&other_ctx, args(SpaceAction::ListResults, &album))
        .await
        .unwrap();
    assert!(hidden["items"].as_array().unwrap().is_empty());
    let visible = tool
        .call(&ctx, args(SpaceAction::ListResults, &album))
        .await
        .unwrap();
    assert_eq!(visible["items"].as_array().unwrap().len(), 1);
    let tree = tool
        .call(&ctx, args(SpaceAction::ListFiles, &album))
        .await
        .unwrap();
    assert_eq!(tree["entries"][0]["last_editor"], "songwriter");
}

#[tokio::test]
async fn a_turn_fenced_to_one_space_cannot_write_in_another() {
    let (tool, album, thesis, home) = tool_with_two_spaces().await;
    let ctx = ToolContext {
        actor_id: "main".into(),
        workspace_fenced: true,
        workspace_override: Some(home.path().join("Album").canonicalize().unwrap()),
        ..Default::default()
    };
    let write = |space: &str| SpaceArgs {
        path: Some("notes.md".into()),
        content: Some("x".into()),
        ..args(SpaceAction::WriteFile, space)
    };
    assert_eq!(
        tool.call(&ctx, default_space()).await.unwrap()["space"]["id"],
        album
    );
    assert!(tool.call(&ctx, write(&album)).await.is_ok());
    assert!(tool.call(&ctx, write(&thesis)).await.is_err());
    assert!(!home.path().join("Thesis/notes.md").exists());
    // A fenced turn cannot enumerate another Space or read its Knowledge through the file tool.
    assert!(tool
        .call(&ctx, args(SpaceAction::ListFiles, &thesis))
        .await
        .is_err());
    let visible = tool
        .call(&ctx, args(SpaceAction::ListSpaces, &thesis))
        .await
        .unwrap();
    assert_eq!(visible["items"].as_array().unwrap().len(), 1);
    assert_eq!(visible["items"][0]["id"], album);
}

#[tokio::test]
async fn a_background_session_only_reads_spaces() {
    let (tool, album, _thesis, home) = tool_with_two_spaces().await;
    let ctx = ToolContext {
        actor_id: "main".into(),
        turn: rushdino_agent::caller::Turn::Background,
        ..Default::default()
    };
    let write = SpaceArgs {
        path: Some("notes.md".into()),
        content: Some("x".into()),
        ..args(SpaceAction::WriteFile, &album)
    };
    assert!(tool.call(&ctx, default_space()).await.is_err());
    assert!(tool.call(&ctx, write).await.is_err());
    assert!(!home.path().join("Album/notes.md").exists());
    assert!(tool
        .call(&ctx, args(SpaceAction::ListFiles, &album))
        .await
        .is_ok());
}

#[tokio::test]
async fn video_edits_require_matching_preview_and_scope() {
    let (tool, space, _, _home) = tool_with_two_spaces().await;
    let ctx = ToolContext {
        actor_id: "editor".into(),
        ..Default::default()
    };
    tool.call(
        &ctx,
        SpaceArgs {
            name: Some("Film".into()),
            kind: Some(NewFileKind::Video),
            ..args(SpaceAction::CreateFile, &space)
        },
    )
    .await
    .unwrap();
    let path = Some("Film.rdvideo".to_owned());
    let read = tool
        .call(
            &ctx,
            SpaceArgs {
                path: path.clone(),
                ..args(SpaceAction::ReadTimeline, &space)
            },
        )
        .await
        .unwrap();
    let revision = read["revision"].as_str().unwrap().to_owned();
    let edit = vec![json!({"op":"append", "path":"source.mov", "durationUs":1000000})];
    let preview_args = || SpaceArgs {
        path: path.clone(),
        base_revision: Some(revision.clone()),
        scope: Some("all".into()),
        edits: Some(edit.clone()),
        ..args(SpaceAction::PreviewEdit, &space)
    };
    let preview = tool.call(&ctx, preview_args()).await.unwrap();
    let token = preview["preview_token"].as_str().unwrap().to_owned();
    assert!(tool
        .call(
            &ctx,
            SpaceArgs {
                scope: Some("captions_only".into()),
                ..preview_args()
            }
        )
        .await
        .is_err());
    assert!(tool
        .call(
            &ctx,
            SpaceArgs {
                scope: Some("captions_only".into()),
                edits: Some(vec![json!({"op":"set_aspect","aspect":"landscape"})]),
                ..preview_args()
            }
        )
        .await
        .is_err());
    let apply = || SpaceArgs {
        action: SpaceAction::ApplyEdit,
        preview_token: Some(token.clone()),
        ..preview_args()
    };
    tool.call(&ctx, apply()).await.unwrap();
    assert!(tool.call(&ctx, apply()).await.is_err());
    let read = tool
        .call(
            &ctx,
            SpaceArgs {
                path: path.clone(),
                ..args(SpaceAction::ReadTimeline, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(read["clips"].as_array().unwrap().len(), 1);
    assert_eq!(read["clips"], preview["after"]["clips"]);
    let operator_named_bot = ToolContext {
        actor_id: "operator".into(),
        ..Default::default()
    };
    assert!(tool
        .call(
            &operator_named_bot,
            SpaceArgs {
                path,
                content: Some(
                    serde_json::to_string(&rushdino_video::Project::new("valid")).unwrap()
                ),
                expected_modified_at: read["modified_at"].as_str().map(str::to_owned),
                ..args(SpaceAction::WriteFile, &space)
            }
        )
        .await
        .is_err());
}

#[tokio::test]
async fn local_check_is_durable_idempotent_and_cancellable() {
    let (tool, space, _, _home) = tool_with_two_spaces().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind("grant")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?,?,?,?,?,?)")
        .bind(&space).bind("entry").bind("@local/footage.mov").bind("footage").bind(42_i64).bind("rev1").execute(pool).await.unwrap();
    let ctx = ToolContext::default();
    let request = || SpaceArgs {
        path: Some("@local/footage.mov".into()),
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
    let (tool, space, _, _home) = tool_with_two_spaces().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind("grant")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?,?,?,?,?,?)")
        .bind(&space).bind("entry").bind("@local/file.txt").bind("text").bind(5_i64).bind("rev").execute(pool).await.unwrap();
    let request = || SpaceArgs {
        path: Some("@local/file.txt".into()),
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
    let (tool, space, _, _home) = tool_with_two_spaces().await;
    let pool = tool.store.pool();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?, 'test')")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?, 'a','@local/brief.txt','text',7,'rev')")
        .bind(&space).execute(pool).await.unwrap();
    let ctx = ToolContext {
        conversation_id: Some("a".into()),
        ..Default::default()
    };
    let request = |action| SpaceArgs {
        path: Some("@local/brief.txt".into()),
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
async fn linked_projects_are_queued_without_prompting_and_notes_stay_on_server() {
    let (tool, space, _, home) = tool_with_two_spaces().await;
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
        assert_eq!(job["path"], format!("@local/Demo.{ext}"));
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
        assert!(!home.path().join(format!("Album/Demo.{ext}")).exists());
    }
    let folder = tool
        .call(
            &ctx,
            SpaceArgs {
                parent: Some("@local".into()),
                name: Some("Cuts".into()),
                ..args(SpaceAction::CreateFolder, &space)
            },
        )
        .await
        .unwrap();
    assert_eq!(folder["path"], "@local/Cuts");
    let doc = tool.call(&ctx, create(NewFileKind::Doc)).await.unwrap();
    assert_eq!(doc["entry"]["path"], "Demo.md");
    assert!(home.path().join("Album/Demo.md").is_file());
    sqlx::query("DELETE FROM space_local_grants WHERE space_id=?")
        .bind(&space)
        .execute(pool)
        .await
        .unwrap();
    assert!(tool.call(&ctx, create(NewFileKind::Song)).await.is_err());
    assert!(!home.path().join("Album/Demo.song").exists());
}
