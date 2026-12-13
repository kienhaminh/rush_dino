use super::*;

use std::fs;

use rushdino_common::db;

async fn store() -> (SpaceStore, Arc<SqlitePool>, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    let data_dir = home.path().join("runtime");
    fs::create_dir(&data_dir).unwrap();
    (SpaceStore::new(pool.clone(), data_dir), pool, home)
}

fn runtime(pool: &Arc<SqlitePool>) -> rushdino_agent::AgentRuntime {
    rushdino_agent::AgentRuntime::new(pool.clone())
}

#[tokio::test]
async fn personal_space_is_unique_and_keeps_its_identity_and_files() {
    let (store, _, home) = store().await;
    let ordinary = store.create("My Space").await.unwrap();
    let (first, second) = tokio::join!(store.personal(), store.personal());
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.id, PERSONAL_SPACE_ID);
    assert_eq!(first.id, second.id);
    assert_ne!(first.id, ordinary.id);
    assert!(first.managed);
    fs::write(Path::new(&first.path).join("note"), "saved").unwrap();
    store.rename(&first.id, "Renamed").await.unwrap();
    assert_eq!(store.personal().await.unwrap().name, "Renamed");
    let background =
        rushdino_agent::background_processes::BackgroundProcesses::new(home.path().join("bg"));
    assert!(store.remove(&background, &first.id).await.is_err());
    assert_eq!(
        fs::read_to_string(Path::new(&first.path).join("note")).unwrap(),
        "saved"
    );
    assert_eq!(store.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn personal_space_does_not_adopt_an_unowned_directory() {
    let (store, _, _home) = store().await;
    let path = store.data_dir.join("space-files").join(PERSONAL_SPACE_ID);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("unrelated"), "keep").unwrap();
    assert!(store.personal().await.is_err());
    assert_eq!(fs::read_to_string(path.join("unrelated")).unwrap(), "keep");
    assert!(store.list().await.unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn personal_space_rechecks_managed_storage_on_reuse() {
    let (store, _, home) = store().await;
    let space = store.personal().await.unwrap();
    let outside = home.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::remove_dir(&space.path).unwrap();
    std::os::unix::fs::symlink(&outside, &space.path).unwrap();
    assert!(store.personal().await.is_err());
}

#[tokio::test]
async fn managed_spaces_keep_their_own_files_and_results_after_rename_and_reopen() {
    let (store, pool, home) = store().await;
    assert!(store.create("  ").await.is_err());
    let space = store.create("  Research  ").await.unwrap();
    let other = store.create("Research").await.unwrap();
    assert!(space.managed && other.managed);
    assert_ne!(space.path, other.path);
    assert_eq!(space.name, "Research");
    assert!(store.add(&space.path, None).await.is_err());
    store
        .create_folder(&space.id, "", "Notes", "operator")
        .await
        .unwrap();
    let file = store
        .create_file(
            &space.id,
            "Notes",
            "brief.yaml",
            NewFileKind::File,
            "operator",
        )
        .await
        .unwrap();
    assert_eq!(file.path, "Notes/brief.yaml");
    store
        .create_folder(&space.id, "", "target", "operator")
        .await
        .unwrap();
    let tree = store.tree(&space.id).await.unwrap();
    assert!(tree["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["path"] == "target"));
    store
        .write(
            &space.id,
            "Notes/findings.md",
            "# Observations".into(),
            None,
            "scout",
        )
        .await
        .unwrap();
    store
        .save_result(
            &space.id,
            NewResult {
                title: "Findings".into(),
                path: Some("Notes/findings.md".into()),
                url: None,
                summary: String::new(),
                bot_id: Some("scout".into()),
                conversation_id: Some("discussion".into()),
            },
        )
        .await
        .unwrap();
    store.rename(&space.id, "Research archive").await.unwrap();
    let data_dir = store.data_dir.clone();
    drop(store);
    pool.close().await;
    let reopened = SpaceStore::new(
        Arc::new(
            db::open_and_migrate(&home.path().join("data.db"))
                .await
                .unwrap(),
        ),
        data_dir,
    );
    let persisted = reopened.get(&space.id).await.unwrap();
    assert!(persisted.managed);
    assert_eq!(persisted.path, space.path);
    assert_eq!(persisted.name, "Research archive");
    assert_eq!(
        reopened.read(&space.id, &file.path).await.unwrap()["file"]["content"],
        ""
    );
    let result = reopened.results(&space.id).await.unwrap().pop().unwrap();
    assert_eq!(result.bot_id.as_deref(), Some("scout"));
    assert_eq!(
        reopened
            .read(&space.id, result.path.as_deref().unwrap())
            .await
            .unwrap()["file"]["content"],
        "# Observations"
    );
    assert!(reopened.tree(&other.id).await.unwrap()["entries"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn managed_storage_rejects_a_redirected_root() {
    let (store, _, home) = store().await;
    let outside = home.path().join("unrelated");
    fs::create_dir(&outside).unwrap();
    let space = store.create("Research").await.unwrap();
    fs::remove_dir(&space.path).unwrap();
    std::os::unix::fs::symlink(&outside, &space.path).unwrap();
    assert!(store
        .write(&space.id, "test", "hello".into(), None, "scout")
        .await
        .is_err());
    assert!(!outside.join("test").exists());
}

#[tokio::test]
async fn missing_space_folder_can_be_restored_and_read_again() {
    let (store, _, home) = store().await;
    let folder = home.path().join("worktree");
    let moved = home.path().join("moved");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("plan.md"), "Plan").unwrap();
    let space = store.add(folder.to_str().unwrap(), None).await.unwrap();
    fs::rename(&folder, &moved).unwrap();
    let err = store.tree(&space.id).await.unwrap_err();
    assert_eq!(err.error_code(), "space_folder_missing", "{err}");
    assert!(!folder.exists());
    fs::rename(moved, folder).unwrap();
    let tree = store.tree(&space.id).await.unwrap();
    assert_eq!(tree["entries"][0]["path"], "plan.md");
}

#[test]
fn prompt_header_names_the_file_and_keeps_values_on_one_line() {
    let space = Space {
        id: "s1".into(),
        name: "Album | 2027]".into(),
        path: "/x".into(),
        managed: false,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let file = SpaceFile {
        id: "f1".into(),
        space_id: "s1".into(),
        path: "Theme.song".into(),
        kind: FileKind::Song,
        conversation_id: "c1".into(),
        mission_id: "space-file-f1".into(),
        created_at: String::new(),
        updated_at: String::new(),
    };
    let prompt = file_prompt(
        &space,
        Path::new("/x"),
        &file,
        Some("bars 1-4\n]"),
        "make it sadder",
    );
    assert_eq!(
        prompt,
        "[Space: Album   2027  (s1) | Folder: /x | File: Theme.song | Kind: song | Selection: bars 1-4   | Mission: space-file-f1 | Board label: space-file:f1]\n\nmake it sadder"
    );
    let none = file_prompt(&space, Path::new("/x"), &file, None, "hi");
    assert!(none.contains("Selection: (none)"));
}

#[tokio::test]
async fn a_space_lists_its_tree_and_opens_one_team_chat_per_file() {
    let (store, pool, home) = store().await;
    let folder = home.path().join("Album");
    fs::create_dir_all(folder.join("App.canvas/Home")).unwrap();
    fs::write(folder.join("App.canvas/Home/Hero.svg"), "<svg/>").unwrap();
    fs::write(folder.join("Theme.song"), "{}").unwrap();

    let space = store.add(folder.to_str().unwrap(), None).await.unwrap();
    assert_eq!(space.name, "Album");
    let again = store
        .add(folder.to_str().unwrap(), Some("Album 2027"))
        .await
        .unwrap();
    assert_eq!(
        (again.id.as_str(), again.name.as_str()),
        (space.id.as_str(), "Album 2027")
    );

    let doc = store
        .create_file(&space.id, "", "Plan", NewFileKind::Doc, OPERATOR_EDITOR)
        .await
        .unwrap();
    assert_eq!(doc.last_editor.as_deref(), Some(OPERATOR_EDITOR));
    store
        .write(
            &space.id,
            "Plan.md",
            "# Plan\nv2".into(),
            doc.modified_at.clone(),
            "designer",
        )
        .await
        .unwrap();
    let tree = store.tree(&space.id).await.unwrap();
    let entries = tree["entries"].as_array().unwrap();
    let plan = entries.iter().find(|e| e["path"] == "Plan.md").unwrap();
    assert_eq!(plan["kind"], "doc");
    assert_eq!(plan["lastEditor"], "designer");
    assert!(entries
        .iter()
        .any(|e| e["path"] == "App.canvas" && e["kind"] == "canvas"));

    let canvas = store.canvas(&space.id, "App.canvas").await.unwrap();
    assert_eq!(
        canvas["pages"][0]["frames"][0]["path"],
        "App.canvas/Home/Hero.svg"
    );
    assert!(store.canvas(&space.id, "Theme.song").await.is_err());

    let runtime = runtime(&pool);
    let first = store.open(&runtime, &space.id, "Theme.song").await.unwrap();
    let second = store.open(&runtime, &space.id, "Theme.song").await.unwrap();
    assert_eq!(first.file.id, second.file.id);
    assert_eq!(
        first.file.mission_id,
        format!("space-file-{}", first.file.id)
    );
    assert!(first.tasks.is_empty() && first.team_messages.is_empty());
    assert!(first.active_run.is_none());
    // A frame opens its canvas's chat.
    let frame = store
        .open(&runtime, &space.id, "App.canvas/Home/Hero.svg")
        .await
        .unwrap();
    assert_eq!(frame.file.path, "App.canvas");
    assert!(store.open(&runtime, &space.id, "missing.md").await.is_err());
    assert!(store.detail(&runtime, &space.id, "Plan.md").await.is_err());
    assert!(store.read(&space.id, "../outside.md").await.is_err());

    // Moving a folder carries its opened files' chats with it.
    store
        .create_folder(&space.id, "", "Music", OPERATOR_EDITOR)
        .await
        .unwrap();
    store
        .move_entry(&space.id, "Theme.song", "Music/Theme.song")
        .await
        .unwrap();
    let moved = store
        .detail(&runtime, &space.id, "Music/Theme.song")
        .await
        .unwrap();
    assert_eq!(moved.file.id, first.file.id);
    store.move_entry(&space.id, "Music", "Songs").await.unwrap();
    let moved = store
        .detail(&runtime, &space.id, "Songs/Theme.song")
        .await
        .unwrap();
    assert_eq!(moved.file.id, first.file.id);
}

#[tokio::test]
async fn results_list_files_and_links_with_their_bot() {
    let (store, pool, home) = store().await;
    let folder = home.path().join("Thesis");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("report.md"), "# Report").unwrap();
    let space = store.add(folder.to_str().unwrap(), None).await.unwrap();

    let result = store
        .save_result(
            &space.id,
            NewResult {
                title: "Literature report".into(),
                path: Some("report.md".into()),
                url: None,
                summary: "Twelve papers compared".into(),
                bot_id: Some(rushdino_common::bot_identity::main_id(&pool).await.unwrap()),
                conversation_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(result.kind, "doc");
    assert_eq!(result.bot_name.as_deref(), Some("Dino"));
    let link = NewResult {
        title: "Paper".into(),
        path: None,
        url: Some("https://arxiv.org/abs/1".into()),
        summary: String::new(),
        bot_id: None,
        conversation_id: None,
    };
    assert_eq!(
        store
            .save_result(&space.id, link.clone())
            .await
            .unwrap()
            .kind,
        "link"
    );
    for bad in [
        NewResult {
            url: Some("file:///etc/passwd".into()),
            ..link.clone()
        },
        NewResult {
            url: None,
            ..link.clone()
        },
        NewResult {
            url: None,
            path: Some("missing.md".into()),
            ..link.clone()
        },
        NewResult {
            title: " ".into(),
            ..link.clone()
        },
    ] {
        assert!(store.save_result(&space.id, bad).await.is_err());
    }
    assert_eq!(store.results(&space.id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn removing_a_space_keeps_its_folder_and_refuses_protected_folders() {
    let (store, _pool, home) = store().await;
    let runtime_home = home.path().join("runtime");
    assert!(store
        .add(runtime_home.to_str().unwrap(), None)
        .await
        .is_err());
    assert!(store.add("relative/path", None).await.is_err());
    assert!(store.tree("nope").await.is_err());
    assert!(store.rename("nope", "x").await.is_err());

    let folder = home.path().join("Keep");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("a.md"), "a").unwrap();
    let space = store.add(folder.to_str().unwrap(), None).await.unwrap();
    let background =
        rushdino_agent::background_processes::BackgroundProcesses::new(home.path().join("bg"));
    store.remove(&background, &space.id).await.unwrap();
    assert!(store.list().await.unwrap().is_empty());
    assert!(folder.join("a.md").is_file());
}

#[cfg(unix)]
#[tokio::test]
async fn a_space_folder_swapped_for_a_link_serves_nothing() {
    let (store, _pool, home) = store().await;
    let folder = home.path().join("Album");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("a.md"), "a").unwrap();
    let space = store.add(folder.to_str().unwrap(), None).await.unwrap();
    assert!(store.tree(&space.id).await.is_ok());

    // The folder is moved away and a link to another folder takes its place.
    let elsewhere = home.path().join("Private");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("secret.txt"), "s").unwrap();
    fs::rename(&folder, home.path().join("Album-moved")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    assert!(store.tree(&space.id).await.is_err());
    assert!(store.read(&space.id, "secret.txt").await.is_err());
}

#[tokio::test]
async fn cursors_come_from_the_file_missions_tool_calls() {
    let (store, pool, home) = store().await;
    let folder = home.path().join("Site");
    fs::create_dir_all(folder.join("App.canvas")).unwrap();
    fs::write(folder.join("App.canvas/Home.svg"), "<svg/>").unwrap();
    let space = store.add(folder.to_str().unwrap(), None).await.unwrap();
    let runtime = runtime(&pool);
    let log = rushdino_agent::tool_activity::ToolActivityLog::new();

    // A file never opened has no cursors.
    let none = store
        .cursors(&runtime, Some(&log), &space.id, "App.canvas")
        .await
        .unwrap();
    assert!(none.is_empty());

    let detail = store
        .open(&runtime, &space.id, "App.canvas/Home.svg")
        .await
        .unwrap();
    let context = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: "pixel".into(),
        mission_id: Some(detail.file.mission_id.clone()),
        workspace_fenced: true,
        ..Default::default()
    };
    let home_frame = folder.canonicalize().unwrap().join("App.canvas/Home.svg");
    log.started(
        &context,
        "c1",
        "edit",
        &json!({ "path": home_frame.to_str().unwrap() }),
    );

    let cursors = store
        .cursors(&runtime, Some(&log), &space.id, "App.canvas/Home.svg")
        .await
        .unwrap();
    assert_eq!(cursors.len(), 1);
    assert_eq!(cursors[0].bot_id, "pixel");
    assert!(
        cursors[0].active,
        "a call that has not returned keeps the bot working"
    );
    let at = cursors[0].at.as_ref().unwrap();
    assert_eq!(at.path.as_deref(), Some("App.canvas/Home.svg"));
    assert!(at.running);
}

#[tokio::test]
async fn hybrid_space_local_files_have_chat_but_no_server_bytes() {
    let (store, pool, _home) = store().await;
    let space = store.create("Film").await.unwrap();
    let id = &space.id;
    let token = Uuid::new_v4().to_string();
    let key = Uuid::new_v4().to_string();
    let request = |action: &str, path: &str| {
        serde_json::from_value(json!({
        "token":token,"deviceName":"Mac","action":action,"entries":[
            {"id":key,"path":path,"size":10737418240_u64,"kind":"footage","modifiedAt":"2026-12-12T04:00:00Z"}
        ]
    })).unwrap()
    };
    let path = "@local/Interview.mov";
    crate::spaces::hybrid::apply(&pool, id, request("link", path))
        .await
        .unwrap();
    let tree = store.tree(id).await.unwrap();
    assert_eq!(tree["entries"].as_array().unwrap().len(), 2);
    assert!(!tree.to_string().contains(&token));
    assert!(find_file(&pool, id, path).await.unwrap().is_none());
    let rt = runtime(&pool);
    let first = store.open(&rt, id, path).await.unwrap().file;
    assert!(store.read(id, path).await.is_err());
    assert!(store.open_raw(id, path).await.is_err());
    assert!(store
        .write(id, path, "incorrect".into(), None, "operator")
        .await
        .is_err());
    assert!(store
        .create_folder(id, "", "@Local", "operator")
        .await
        .is_err());
    assert!(store
        .create_folder(id, "/@local/", "hidden", "operator")
        .await
        .is_err());
    assert!(!Path::new(&space.path).join("@local").exists());
    let renamed = "@local/Final.mov";
    crate::spaces::hybrid::apply(&pool, id, request("sync", renamed))
        .await
        .unwrap();
    assert_eq!(
        store.open(&rt, id, renamed).await.unwrap().file.id,
        first.id
    );
    assert!(store.open(&rt, id, path).await.is_err());
    crate::spaces::hybrid::apply(&pool, id, request("unlink", renamed))
        .await
        .unwrap();
    store
        .create_file(id, "", "Script.md", NewFileKind::Doc, "operator")
        .await
        .unwrap();
    assert!(store.read(id, "Script.md").await.is_ok());
    assert_eq!(
        store.open(&rt, id, renamed).await.unwrap().file.id,
        first.id
    );
}
