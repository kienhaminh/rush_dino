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
    assert!(store.read(PERSONAL_SPACE_ID, "private.md").await.is_err());
    assert!(store
        .write_cas(
            PERSONAL_SPACE_ID,
            "private.md",
            "changed".into(),
            None,
            "operator"
        )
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
    let prompt = file_prompt(&space, &first, "Question");
    assert!(prompt.contains(path));
    assert!(!prompt.contains("Folder:"));
    let publish = |path: &str| {
        let input = NewResult {
            title: "Interview".into(),
            path: Some(path.into()),
            url: None,
            summary: String::new(),
            bot_id: None,
            conversation_id: Some(first.conversation_id.clone()),
        };
        store.publish_result(id, input, "publish", Some("run"), Default::default())
    };
    assert!(publish("Interview.mov").await.is_err());
    assert!(publish("@local/missing.mov").await.is_err());
    let saved = publish(path).await.unwrap();
    assert_eq!(saved.path.as_deref(), Some(path));
    assert!(saved.manifest.unwrap().is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM context_hub_sources")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        0
    );
    let renamed = "@local/Final cut.mov";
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
    assert!(store.read(id, "Script.md").await.is_err());
    assert_eq!(publish(path).await.unwrap().id, saved.id);
    assert_eq!(
        store.results(id).await.unwrap()[0].path.as_deref(),
        Some(renamed)
    );
    assert_eq!(
        store.tree(id).await.unwrap()["entries"][0]["needsRelink"],
        true
    );
    assert_eq!(
        store.open(&rt, id, renamed).await.unwrap().file.id,
        first.id
    );

    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,reason,created_at,updated_at) VALUES ('run','chat','failed','Interview','test','test',?,?,?)")
        .bind(rushdino_agent::runtime::RESTART_INTERRUPTED_REASON).bind(now_iso()).bind(now_iso())
        .execute(&*pool).await.unwrap();
    for _ in 0..2 {
        crate::spaces::delivery_recovery::run(&pool).await.unwrap();
    }
    let messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=?")
            .bind(first.conversation_id)
            .fetch_all(&*pool)
            .await
            .unwrap();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains(&format!("rushdino://space/{id}/%40local%2FFinal%20cut.mov")));
}
