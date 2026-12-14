use super::*;
use rushdino_common::db;

#[tokio::test]
async fn link_publication_retries_without_copying_remote_content() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("runtime");
    std::fs::create_dir(&data).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("db.sqlite"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool, data);
    let space = store.personal().await.unwrap();
    let input = NewResult {
        title: "Reference".into(),
        path: None,
        url: Some("https://example.org/page".into()),
        summary: String::new(),
        bot_id: None,
        conversation_id: Some("chat".into()),
    };
    let first = store
        .publish_result(
            &space.id,
            input.clone(),
            "link-op",
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let retry = store
        .publish_result(&space.id, input, "link-op", None, Default::default())
        .await
        .unwrap();
    assert_eq!(first.id, retry.id);
    assert_eq!(first.url.as_deref(), Some("https://example.org/page"));
    assert!(first.manifest.unwrap().is_empty());
}
