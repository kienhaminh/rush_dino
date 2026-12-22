use super::*;

use std::fs;

use rushdino_agent::AgentMessageStore;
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

fn groups(pool: &Arc<SqlitePool>) -> Groups {
    Groups::new(Arc::new(AgentMessageStore::new(pool.clone())))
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
    let path = "Interview.mov";
    crate::spaces::hybrid::apply(&pool, id, request("link", path))
        .await
        .unwrap();
    let tree = store.tree(id).await.unwrap();
    assert_eq!(tree["entries"].as_array().unwrap().len(), 2);
    assert!(!tree.to_string().contains(&token));
    assert!(find_file(&pool, id, path).await.unwrap().is_none());
    let first = store.open(&groups(&pool), id, path).await.unwrap().file;
    assert!(store.read(id, path).await.is_err());
    assert!(store.open_raw(id, path).await.is_err());
    assert!(first.group_id.is_some());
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
        store
            .open(&groups(&pool), id, renamed)
            .await
            .unwrap()
            .file
            .id,
        first.id
    );
    assert!(store.open(&groups(&pool), id, path).await.is_err());
    crate::spaces::hybrid::apply(&pool, id, request("unlink", renamed))
        .await
        .unwrap();
    assert!(store.read(id, "Script.md").await.is_err());
    assert_eq!(
        store.tree(id).await.unwrap()["entries"][0]["needsRelink"],
        true
    );
    assert_eq!(
        store
            .open(&groups(&pool), id, renamed)
            .await
            .unwrap()
            .file
            .id,
        first.id
    );
}
