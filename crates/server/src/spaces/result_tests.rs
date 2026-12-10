use super::*;
use rushdino_common::db;

#[tokio::test]
async fn delivered_project_remains_readable_and_retry_does_not_duplicate_it() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("runtime");
    std::fs::create_dir(&data).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("db.sqlite"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool.clone(), data);
    sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('chat', 'Chat', 'test', '2026-01-01', '2026-01-01')").execute(pool.as_ref()).await.unwrap();
    let space = store.create("project").await.unwrap();
    std::fs::write(Path::new(&space.path).join("report.md"), b"report A").unwrap();
    std::fs::write(Path::new(&space.path).join("data.csv"), b"data A").unwrap();
    let input = NewResult {
        title: "report".into(),
        path: Some("report.md".into()),
        url: None,
        summary: "".into(),
        bot_id: Some("bot".into()),
        conversation_id: Some("chat".into()),
    };
    let paths = vec!["report.md".into(), "data.csv".into()];
    let pages = vec![rushdino_agent::KnowledgeRead {
        space_id: "space".into(),
        path: "page.md".into(),
        revision: "page-rev".into(),
        url: "rushdino://page/rev".into(),
        title: "Page".into(),
    }];
    let skills = vec![rushdino_agent::SkillRead {
        name: "research".into(),
        revision: "skill-rev".into(),
    }];
    let first = store
        .publish_result(
            &space.id,
            input.clone(),
            paths.clone(),
            "operation-a",
            Some("run"),
            rushdino_agent::RunEvidence {
                sources: vec!["input-rev".into()],
                knowledge_reads: pages.clone(),
                skill_reads: skills.clone(),
            },
        )
        .await
        .unwrap();
    let retry = store
        .publish_result(
            &space.id,
            input.clone(),
            paths.clone(),
            "operation-a",
            Some("run"),
            rushdino_agent::RunEvidence {
                sources: vec!["input-rev".into()],
                knowledge_reads: pages.clone(),
                skill_reads: skills.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(first.id, retry.id);
    let stored = store.results(&space.id).await.unwrap().pop().unwrap();
    assert_eq!(stored.sources.unwrap(), vec!["input-rev"]);
    assert_eq!(stored.knowledge_reads.unwrap()[0]["revision"], "page-rev");
    assert_eq!(stored.skill_reads.unwrap()[0]["revision"], "skill-rev");
    assert_eq!(store.results(&space.id).await.unwrap().len(), 1);
    std::fs::write(Path::new(&space.path).join("report.md"), b"report B").unwrap();
    std::fs::write(Path::new(&space.path).join("data.csv"), b"data B").unwrap();
    let recovered = store
        .publish_result(
            &space.id,
            input.clone(),
            paths.clone(),
            "operation-a",
            Some("other-run"),
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(recovered.id, first.id);
    let mut different = input.clone();
    different.title = "different request".into();
    assert!(matches!(
        store
            .publish_result(
                &space.id,
                different,
                paths.clone(),
                "operation-a",
                Some("run"),
                Default::default()
            )
            .await,
        Err(AppError::Conflict(_))
    ));
    let second = store
        .publish_result(
            &space.id,
            input.clone(),
            paths.clone(),
            "operation-b",
            Some("run"),
            Default::default(),
        )
        .await
        .unwrap();
    std::fs::rename(&space.path, home.path().join("renamed")).unwrap();
    let recovered_offline = store
        .publish_result(
            &space.id,
            input,
            paths,
            "operation-a",
            None,
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(recovered_offline.id, first.id);
    for (result, report, data) in [
        (first, b"report A".as_slice(), b"data A".as_slice()),
        (second, b"report B".as_slice(), b"data B".as_slice()),
    ] {
        for entry in result.manifest.unwrap() {
            let item = crate::context_hub::metadata(&pool, &entry.source_id)
                .await
                .unwrap();
            let bytes = crate::context_hub::read_range(&pool, &item, 0, 100)
                .await
                .unwrap();
            assert_eq!(
                bytes,
                if entry.path == "report.md" {
                    report
                } else {
                    data
                }
            );
        }
    }
}

#[tokio::test]
async fn cas_create_replay_and_stale_updates_preserve_the_current_file() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("runtime");
    std::fs::create_dir(&data).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("db.sqlite"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool, data);
    let space = store.create("notes").await.unwrap();
    let (_, revision_a) = store
        .write_cas(&space.id, "note.md", "A".into(), None, "bot")
        .await
        .unwrap();
    let (_, replay) = store
        .write_cas(&space.id, "note.md", "A".into(), None, "bot")
        .await
        .unwrap();
    assert_eq!(revision_a, replay);
    assert!(matches!(
        store
            .write_cas(&space.id, "note.md", "B".into(), None, "bot")
            .await,
        Err(AppError::Conflict(_))
    ));
    let (_, revision_b) = store
        .write_cas(&space.id, "note.md", "B".into(), Some(&revision_a), "bot")
        .await
        .unwrap();
    assert_ne!(revision_a, revision_b);
    assert!(matches!(
        store
            .write_cas(&space.id, "note.md", "C".into(), Some(&revision_a), "bot")
            .await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(
        std::fs::read(Path::new(&space.path).join("note.md")).unwrap(),
        b"B"
    );
}

#[tokio::test]
async fn publication_streams_a_media_file_larger_than_eight_mib() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("runtime");
    std::fs::create_dir(&data).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&home.path().join("db.sqlite"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool.clone(), data);
    let space = store.create("media").await.unwrap();
    let bytes = vec![0x7d; 9 * 1024 * 1024 + 17];
    std::fs::write(Path::new(&space.path).join("audio.bin"), &bytes).unwrap();
    let input = NewResult {
        title: "media".into(),
        path: Some("audio.bin".into()),
        url: None,
        summary: String::new(),
        bot_id: None,
        conversation_id: Some("chat".into()),
    };
    let result = store
        .publish_result(
            &space.id,
            input,
            vec!["audio.bin".into()],
            "media-op",
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let entry = &result.manifest.unwrap()[0];
    assert_eq!(entry.size, bytes.len() as u64);
    let source = crate::context_hub::metadata(&pool, &entry.source_id)
        .await
        .unwrap();
    let tail = crate::context_hub::read_range(&pool, &source, (bytes.len() - 31) as u64, 31)
        .await
        .unwrap();
    assert_eq!(tail, bytes[bytes.len() - 31..]);
}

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
    let space = store.create("links").await.unwrap();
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
            vec![],
            "link-op",
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let retry = store
        .publish_result(
            &space.id,
            input,
            vec![],
            "link-op",
            None,
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(first.id, retry.id);
    assert_eq!(first.url.as_deref(), Some("https://example.org/page"));
    assert!(first.manifest.unwrap().is_empty());
}

#[tokio::test]
async fn sqlite_full_rolls_back_the_delivery_and_retry_can_finish() {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("runtime");
    std::fs::create_dir(&data).unwrap();
    let database = data.join("test.db");
    db::open_and_migrate(&database).await.unwrap().close().await;
    let pool = Arc::new(
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&database)
                    .foreign_keys(true),
            )
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool.clone(), data);
    let space = store.create("Music").await.unwrap();
    let samples = vec![0x5a; 2 * 1024 * 1024];
    std::fs::write(Path::new(&space.path).join("take.raw"), &samples).unwrap();
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let limit = format!("PRAGMA max_page_count={}", pages + 2);
    sqlx::query(&limit).execute(pool.as_ref()).await.unwrap();
    let input = NewResult {
        title: "Take".into(),
        path: Some("take.raw".into()),
        url: None,
        summary: String::new(),
        bot_id: Some("main".into()),
        conversation_id: Some("test-conversation".into()),
    };
    let publish = || {
        store.publish_result(
            &space.id,
            input.clone(),
            vec!["take.raw".into()],
            "delivery",
            Some("run"),
            Default::default(),
        )
    };
    let error = publish().await.unwrap_err();
    assert!(error.to_string().to_lowercase().contains("full"), "{error}");
    for table in [
        "context_hub_sources",
        "context_hub_pieces",
        "space_results",
        "context_result_receipts",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(count, 0, "partial {table}");
    }
    sqlx::query("PRAGMA max_page_count=2147483646")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let saved = publish().await.unwrap();
    assert_eq!(saved.id, publish().await.unwrap().id);
    assert_eq!(
        saved.manifest.unwrap()[0].sha256,
        rushdino_common::digest::sha256_hex(&samples)
    );
}
