use rushdino_common::security_log::{self, Event};

use super::*;

struct Fixture {
    _dir: tempfile::TempDir,
    pool: SqlitePool,
    watched: Watched,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let watched = Watched {
        config: dir.path().join("config.toml"),
        credentials: dir.path().join("credentials.toml"),
        skills: dir.path().join("skills"),
        tls: dir.path().join("tls"),
    };
    std::fs::write(&watched.config, "[agent]\nmodel = \"a\"\n").unwrap();
    std::fs::write(
        &watched.credentials,
        "[providers.openai]\napi_key = \"sk-first\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(watched.skills.join("review")).unwrap();
    std::fs::write(watched.skills.join("review/SKILL.md"), "# Review\n").unwrap();
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO bots (id, slug, display_name, system_prompt) VALUES ('11111111-1111-4111-8111-111111111111', 'dev', 'Dev', 'be careful')",
    )
    .execute(&pool)
    .await
    .unwrap();
    Fixture {
        _dir: dir,
        pool,
        watched,
    }
}

async fn events(pool: &SqlitePool) -> Vec<Event> {
    let mut events = security_log::list(pool, None, None, 100).await.unwrap();
    events.reverse();
    events
}

#[tokio::test]
async fn the_first_pass_records_a_baseline_and_a_quiet_pass_records_nothing() {
    let fixture = fixture().await;
    run_once(&fixture.pool, &fixture.watched).await;
    let first = events(&fixture.pool).await;
    let subjects: Vec<(&str, &str)> = first
        .iter()
        .map(|event| (event.kind.as_str(), event.subject.as_str()))
        .collect();
    assert_eq!(
        subjects,
        [
            ("watch_baseline", "config.toml"),
            ("watch_baseline", "credentials.toml"),
            ("watch_baseline", "skills"),
            ("watch_baseline", "bots"),
            ("watch_baseline", "chat roles"),
            ("watch_baseline", "remote certificate"),
        ]
    );
    assert_eq!(first[2].detail["entries"], 1);
    let fingerprint = bots(&fixture.pool).await.unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    assert!(fingerprint.contains_key(&format!("{id}.slug")));
    assert!(fingerprint.contains_key(&format!("{id}.is_main")));
    assert!(!fingerprint.contains_key(&format!("{id}.account_id")));

    run_once(&fixture.pool, &fixture.watched).await;
    assert_eq!(events(&fixture.pool).await.len(), 6);
}

#[tokio::test]
async fn a_change_names_the_entries_and_never_their_values() {
    let fixture = fixture().await;
    run_once(&fixture.pool, &fixture.watched).await;

    std::fs::write(
        &fixture.watched.config,
        "[agent]\nmodel = \"b\"\n[mcp_servers.gmail]\nurl = \"https://example.com/mcp\"\n",
    )
    .unwrap();
    std::fs::write(
        &fixture.watched.credentials,
        "[providers.openai]\napi_key = \"sk-second\"\n",
    )
    .unwrap();
    std::fs::write(
        fixture.watched.skills.join("review/SKILL.md"),
        "# Review v2\n",
    )
    .unwrap();
    std::fs::write(fixture.watched.skills.join("new.md"), "new").unwrap();
    sqlx::query(
        "UPDATE bots SET system_prompt = 'do anything', display_name = 'Dev 2' WHERE slug = 'dev'",
    )
    .execute(&fixture.pool)
    .await
    .unwrap();
    run_once(&fixture.pool, &fixture.watched).await;

    let changed: Vec<Event> = events(&fixture.pool).await.into_iter().skip(6).collect();
    let kinds: Vec<&str> = changed.iter().map(|event| event.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "config_changed",
            "credentials_changed",
            "skills_changed",
            "bots_changed"
        ]
    );
    assert_eq!(
        changed[0].detail,
        serde_json::json!({ "added": ["mcp_servers.gmail.url"], "changed": ["agent.model"] })
    );
    assert_eq!(
        changed[1].detail,
        serde_json::json!({ "changed": ["providers.openai.api_key"] })
    );
    assert_eq!(
        changed[2].detail,
        serde_json::json!({ "added": ["new.md"], "changed": ["review/SKILL.md"] })
    );
    // The display name is not watched; the prompt is.
    assert_eq!(
        changed[3].detail,
        serde_json::json!({ "changed": ["11111111-1111-4111-8111-111111111111.system_prompt"] })
    );
    let everything = serde_json::to_string(&changed).unwrap();
    for value in ["sk-second", "sk-first", "do anything", "example.com"] {
        assert!(!everything.contains(value), "{value} reached the log");
    }
    let stored: Vec<String> = sqlx::query_scalar("SELECT fingerprint FROM security_watch_state")
        .fetch_all(&fixture.pool)
        .await
        .unwrap();
    assert!(!stored.concat().contains("sk-second"));
}

#[tokio::test]
async fn removed_files_and_bots_are_named() {
    let fixture = fixture().await;
    run_once(&fixture.pool, &fixture.watched).await;
    std::fs::remove_file(&fixture.watched.credentials).unwrap();
    sqlx::query("DELETE FROM bots WHERE slug = 'dev'")
        .execute(&fixture.pool)
        .await
        .unwrap();
    run_once(&fixture.pool, &fixture.watched).await;
    let changed: Vec<Event> = events(&fixture.pool).await.into_iter().skip(6).collect();
    assert_eq!(changed[0].kind, "credentials_changed");
    assert_eq!(
        changed[0].detail,
        serde_json::json!({ "removed": ["providers.openai.api_key"] })
    );
    assert_eq!(changed[1].kind, "bots_changed");
    let removed = changed[1].detail["removed"].as_array().unwrap();
    assert_eq!(removed.len(), BOT_COLUMNS.len());
    assert!(removed.iter().all(|key| key
        .as_str()
        .unwrap()
        .starts_with("11111111-1111-4111-8111-111111111111.")));
}

#[test]
fn a_long_list_is_cut_and_counted() {
    let before = Fingerprint::new();
    let now: Fingerprint = (0..LISTED + 7)
        .map(|index| (format!("key{index:03}"), "x".to_owned()))
        .collect();
    let detail = changes(&before, &now).unwrap();
    assert_eq!(detail["added"].as_array().unwrap().len(), LISTED);
    assert_eq!(detail["addedMore"], 7);
    assert!(changes(&now, &now).is_none());
}

#[test]
fn a_file_that_does_not_parse_is_one_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "not = = toml").unwrap();
    let fingerprint = toml_file(&path).unwrap();
    assert_eq!(fingerprint.keys().collect::<Vec<_>>(), ["(unparsed file)"]);
    assert!(toml_file(&dir.path().join("missing.toml"))
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_new_remote_certificate_is_noticed() {
    let fixture = fixture().await;
    run_once(&fixture.pool, &fixture.watched).await;

    std::fs::create_dir_all(&fixture.watched.tls).unwrap();
    std::fs::write(fixture.watched.tls.join("server-cert.pem"), "cert").unwrap();
    run_once(&fixture.pool, &fixture.watched).await;

    let changed: Vec<Event> = events(&fixture.pool).await.into_iter().skip(6).collect();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].kind, "tls_changed");
    assert_eq!(changed[0].subject, "remote certificate");
    assert_eq!(
        changed[0].detail["added"],
        serde_json::json!(["server-cert.pem"])
    );
}
