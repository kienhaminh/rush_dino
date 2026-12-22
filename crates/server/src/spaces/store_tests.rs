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
async fn personal_space_is_unique_without_allocating_a_folder() {
    let (store, _, home) = store().await;
    let (first, second) = tokio::join!(store.personal(), store.personal());
    assert_eq!(first.unwrap().id, PERSONAL_SPACE_ID);
    assert_eq!(second.unwrap().id, PERSONAL_SPACE_ID);
    assert_eq!(store.list().await.unwrap().len(), 1);
    assert!(!home.path().join("runtime/space-files").exists());
}

#[tokio::test]
async fn legacy_rows_stay_private_and_unmodified() {
    let (store, pool, home) = store().await;
    let root = home.path().join("private");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("private.md"), "legacy").unwrap();
    sqlx::query("INSERT INTO spaces(id,name,path,managed) VALUES (?, 'Private', ?,1), ('other','Other','/missing',0)")
        .bind(PERSONAL_SPACE_ID).bind(root.to_str().unwrap()).execute(&*pool).await.unwrap();
    let listed = store.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "My Space");
    assert!(listed[0].path.is_empty());
    assert!(!listed[0].managed);
    assert!(store.get("other").await.is_err());
    let tree = store.tree(PERSONAL_SPACE_ID).await.unwrap();
    assert_eq!(tree["entries"], json!([]));
    assert!(store
        .open_row(PERSONAL_SPACE_ID, "private.md")
        .await
        .is_err());
    assert_eq!(
        fs::read_to_string(root.join("private.md")).unwrap(),
        "legacy"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM spaces WHERE id='other' OR (name='Private' AND path=?)"
        )
        .bind(root.to_str().unwrap())
        .fetch_one(&*pool)
        .await
        .unwrap(),
        2
    );
}

#[tokio::test]
async fn server_pins_and_retired_missions_cannot_resume_as_local() {
    let (_, pool, _home) = store().await;
    ensure_local_mission(&pool, "new").await.unwrap();
    sqlx::query(
        "INSERT INTO mission_folders(mission_id,folder) VALUES ('old','/missing'),('retired','')",
    )
    .execute(&*pool)
    .await
    .unwrap();
    for mission in ["old", "retired"] {
        assert!(ensure_local_mission(&pool, mission).await.is_err());
    }
}

#[tokio::test]
async fn local_files_have_chat_but_no_server_bytes() {
    let (store, pool, _home) = store().await;
    let space = store.personal().await.unwrap();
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
    let path = "Interview.mov";
    crate::spaces::hybrid::apply(&pool, id, request("link", path))
        .await
        .unwrap();
    let tree = store.tree(id).await.unwrap();
    assert_eq!(tree["entries"].as_array().unwrap().len(), 2);
    assert!(!tree.to_string().contains(&token));
    assert!(find_file(&pool, id, path).await.unwrap().is_none());
    let rt = runtime(&pool);
    let first = store.open(&rt, id, path).await.unwrap().file;
    let prompt = file_prompt(&space, &first, "Question");
    assert!(prompt.contains(path));
    assert!(!prompt.contains("Folder:"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM context_hub_sources")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        0
    );
    let renamed = "Final cut.mov";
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
    assert_eq!(
        store.tree(id).await.unwrap()["entries"][0]["needsRelink"],
        true
    );
    assert_eq!(
        store.open(&rt, id, renamed).await.unwrap().file.id,
        first.id
    );
}

#[tokio::test]
async fn personal_handles_existing_empty_path_and_detail_normalizes_canvas_child() {
    let (store, pool, _home) = store().await;
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('legacy-empty','Legacy','')")
        .execute(&*pool)
        .await
        .unwrap();
    let space = store.personal().await.unwrap();
    assert_eq!(space.id, PERSONAL_SPACE_ID);
    assert!(space.path.is_empty());

    let token = Uuid::new_v4().to_string();
    let canvas_id = Uuid::new_v4().to_string();
    let req = serde_json::from_value(json!({
        "token": token,
        "deviceName": "Mac",
        "action": "link",
        "entries": [{"id": canvas_id, "path": "Deck.canvas", "kind": "canvas"}]
    }))
    .unwrap();
    crate::spaces::hybrid::apply(&pool, &space.id, req)
        .await
        .unwrap();
    let rt = runtime(&pool);
    let opened = store.open(&rt, &space.id, "Deck.canvas").await.unwrap();
    let detail = store
        .detail(&rt, &space.id, "Deck.canvas/Slide1.svg")
        .await
        .unwrap();
    assert_eq!(detail.file.id, opened.file.id);
    assert_eq!(detail.file.path, "Deck.canvas");
}

#[tokio::test]
async fn working_in_preserves_state_and_deduplicates_per_bot() {
    let (store, pool, _home) = store().await;
    let space = store.personal().await.unwrap();
    let file = SpaceFile {
        id: "f1".into(),
        space_id: space.id.clone(),
        path: "notes.md".into(),
        kind: FileKind::Doc,
        conversation_id: "c1".into(),
        mission_id: "m1".into(),
        created_at: now_iso(),
        updated_at: now_iso(),
    };
    let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO agent_messages(id,from_agent,to_agent,kind,content,state,mission_id,created_at) VALUES
         ('p1','op',?,'request','work','pending','m1','2026-01-01'),
         ('p2','op','pixel','request','work1','pending','m1','2026-01-01'),
         ('p3','op','pixel','request','work2','processing','m1','2026-01-01')",
    )
    .bind(&main)
    .execute(&*pool)
    .await
    .unwrap();
    let mut runs = std::collections::HashMap::new();
    runs.insert("c1".into(), ("r1".into(), "awaiting_approval".into()));
    let working = store.working_in(&runs, &file).await.unwrap();
    assert_eq!(working.len(), 2);
    assert_eq!(working[0].bot_id, main);
    assert_eq!(working[0].state, "awaiting_approval");
    assert_eq!(working[0].run_id.as_deref(), Some("r1"));
    assert_eq!(working[1].bot_id, "pixel");
    assert_eq!(working[1].state, "processing");
}

#[tokio::test]
async fn presence_batches_active_files_and_excludes_archived_rows() {
    let (store, pool, _home) = store().await;
    let space = store.personal().await.unwrap();
    sqlx::query(
        "INSERT INTO space_files(id,space_id,path,conversation_id,mission_id,archived_at) VALUES
         ('active1',?,'a.md','ca','ma',NULL),
         ('arch1',?,'.rushdino-archived/arch1/b.md','cb','mb','2026-01-01T00:00:00Z'),
         ('arch2',?,'.rushdino-archived/arch2/c.md','cc','mc',NULL)",
    )
    .bind(&space.id)
    .bind(&space.id)
    .bind(&space.id)
    .execute(&*pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_messages(id,from_agent,to_agent,kind,content,state,mission_id,created_at) VALUES
         ('m1','op','pixel','request','work','processing','ma','2026-01-01'),
         ('m2','op','pixel','request','old1','pending','mb','2026-01-01'),
         ('m3','op','pixel','request','old2','processing','mc','2026-01-01')",
    )
    .execute(&*pool)
    .await
    .unwrap();
    let rt = runtime(&pool);
    let presence = store.presence(&rt, &space.id).await.unwrap();
    assert_eq!(presence.len(), 1);
    assert_eq!(presence[0].path, "a.md");
    assert_eq!(presence[0].bot_id, "pixel");
    assert_eq!(presence[0].state, "processing");
}
