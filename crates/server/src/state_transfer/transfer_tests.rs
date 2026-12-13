use std::path::{Path, PathBuf};

use rushdino_common::{bot_service_identity, db, init, CredentialsConfig};
use sqlx::SqlitePool;

use super::{bundle::*, *};

const SCOUT: &str = "22222222-2222-4222-8222-222222222222";
const MAIN: &str = "00000000-0000-4000-8000-000000000001";

struct Server {
    _dir: tempfile::TempDir,
    home: PathBuf,
    database: PathBuf,
}

impl Server {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("runtime");
        init::ensure_rushdino_dir_at(&home).unwrap();
        let database = home.join("data.db");
        Self {
            _dir: dir,
            home,
            database,
        }
    }

    fn db(&self) -> PathBuf {
        self.database.clone()
    }

    /// An import into this server that does `mode`.
    fn import(&self, mode: ImportMode) -> ImportTarget<'_> {
        ImportTarget {
            home: &self.home,
            database: &self.database,
            mode,
        }
    }

    async fn pool(&self) -> SqlitePool {
        db::open_and_migrate(&self.db()).await.unwrap()
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.home.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.home.join(rel)).ok()
    }

    fn real_home(&self) -> String {
        self.home
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
}

async fn scalar(pool: &SqlitePool, sql: &str) -> String {
    sqlx::query_scalar::<_, String>(sql)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A source server with a bot, a chat, a managed Space, a paired desktop, a Telegram
/// connection, a routine, a trace, files and settings.
async fn assert_imported_bot_data(source: &Server, pool: &SqlitePool, expected_traces: i64) {
    assert_eq!(
        count(
            pool,
            "SELECT COUNT(*) FROM trace_bot_services WHERE trace_id='t1'"
        )
        .await,
        expected_traces
    );
    let source_pool = source.pool().await;
    let expected = bot_service_identity::list_for_bot(&source_pool, SCOUT)
        .await
        .unwrap();
    assert_eq!(expected.items.len(), 1);
    assert_eq!(
        bot_service_identity::list_for_bot(pool, SCOUT)
            .await
            .unwrap()
            .items,
        expected.items
    );
    source_pool.close().await;
    assert_eq!(
        scalar(
            pool,
            "SELECT lesson FROM bot_personal_lessons WHERE bot_id='22222222-2222-4222-8222-222222222222'"
        )
        .await,
        "Test a sample"
    );
}

// A shared Main models snapshots descended from the same home.
async fn share_main(pool: &SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let trigger: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='bot_identity_fixed'",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    sqlx::query("DROP TRIGGER bot_identity_fixed")
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("UPDATE bots SET id=? WHERE is_main=1")
        .bind(MAIN)
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(&trigger).execute(&mut *conn).await.unwrap();
}

async fn source() -> Server {
    let server = Server::new();
    let pool = server.pool().await;
    share_main(&pool).await;
    let space = format!("{}/space-files/s1", server.real_home());
    std::fs::create_dir_all(&space).unwrap();
    for sql in [
        "INSERT INTO bots (id, slug, display_name) VALUES ('22222222-2222-4222-8222-222222222222', 'scout', 'Scout')".to_owned(),
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('c1', 'Plan', 'desktop', '2026-12-01', '2026-12-01')"
            .to_owned(),
        format!(
            "INSERT INTO spaces (id, name, path, managed) VALUES ('s1', 'Notes', '{space}', 1)"
        ),
        format!("INSERT INTO mission_folders (mission_id, folder) VALUES ('m1', '{space}')"),
        "INSERT INTO operator_devices (id, name, public_key, created_at) \
         VALUES ('dev_source', 'Mac', 'pk-source', 1)"
            .to_owned(),
        "INSERT INTO bot_telegram_connections (agent_id, enabled, state) \
         VALUES ('22222222-2222-4222-8222-222222222222', 1, 'connected')"
            .to_owned(),
        "INSERT INTO agent_loops (id, agent_id, name, prompt, created_at, updated_at) \
         VALUES ('r1', '22222222-2222-4222-8222-222222222222', 'Daily', 'Report', '2026-12-01', '2026-12-01')"
            .to_owned(),
        "INSERT INTO trace_spans (span_id, trace_id, kind, name, status, started_at, created_at) \
         VALUES ('sp1', 't1', 'llm', 'turn', 'ok', '2026-12-01', '2026-12-01')"
            .to_owned(),
    ] {
        sqlx::query(&sql).execute(&pool).await.unwrap();
    }
    let identity = bot_service_identity::resolve(&pool, SCOUT, "telegram")
        .await
        .unwrap();
    bot_service_identity::record_trace(&pool, "t1", &identity)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_personal_lessons (bot_id, lesson, search_text, created_at) VALUES ('22222222-2222-4222-8222-222222222222','Test a sample','test a sample','2026-12-01')")
        .execute(&pool).await.unwrap();
    pool.close().await;
    server.write("work/notes.md", "from the source");
    server.write("space-files/s1/a.txt", "space file");
    server.write("skills/custom/SKILL.md", "---\nname: custom\n---\n");
    server.write(
        "config.toml",
        "host = \"127.0.0.1\"\nport = 1111\n\n[agent]\nthinking_level = \"high\"\n\n[browser]\ncdp = \"http://127.0.0.1:9222\"\n",
    );
    let mut credentials = CredentialsConfig {
        api_secret: Some("source-secret".into()),
        tinyfish_api_key: Some("tf-key".into()),
        ..CredentialsConfig::default()
    };
    credentials.profiles.insert(
        "keyed".into(),
        rushdino_common::config::ProfileSecrets {
            api_key: Some("k1".into()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "signed-in".into(),
        rushdino_common::config::ProfileSecrets {
            access_token: Some("tok".into()),
            refresh_token: Some("ref".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&server.home.join("credentials.toml"))
        .unwrap();
    server
}

/// A receiving server with a paired desktop, a file of its own and its own settings.
async fn target() -> Server {
    let server = Server::new();
    let pool = server.pool().await;
    share_main(&pool).await;
    sqlx::query(
        "INSERT INTO operator_devices (id, name, public_key, created_at) \
         VALUES ('dev_target', 'Desktop', 'pk-target', 2)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    server.write("work/old.txt", "target's own");
    server.write(
        "config.toml",
        "host = \"0.0.0.0\"\nport = 2222\n\n[browser]\nbinary = \"/opt/agent-browser\"\n",
    );
    CredentialsConfig {
        api_secret: Some("target-secret".into()),
        ..CredentialsConfig::default()
    }
    .save_to_path(&server.home.join("credentials.toml"))
    .unwrap();
    server
}

async fn export(source: &Server, key: &[u8; 32], options: ExportOptions) -> PathBuf {
    let out = source.home.join("bundle.rdstate");
    let pool = source.pool().await;
    let manifest = export_bundle(
        &source.home,
        &pool,
        &out,
        BundleKey::Raw(*key),
        options,
        "mac".into(),
    )
    .await
    .unwrap();
    pool.close().await;
    assert_eq!(manifest.server_name, "mac");
    assert_eq!(manifest.schema_version, db::latest_schema_version());
    // Main and Scout.
    assert_eq!(manifest.counts["bots"], 2);
    assert!(!source.home.join(DIR).read_dir().unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("export-")
    }));
    out
}

#[tokio::test]
async fn a_merge_adds_what_the_target_lacks_and_undo_takes_it_back_out() {
    let source = source().await;
    let target = target().await;
    for (server, goal_id) in [(&source, "source-watch"), (&target, "target-watch")] {
        let pool = server.pool().await;
        sqlx::query("INSERT INTO heartbeat_goals
            (id, request_key, chat_id, task_id, request, mode, condition, wake_at, initial_wake_at, status, created_at, updated_at)
            VALUES (?1, ?1, 'desktop','board-task','Check','once','unassigned','2026-12-01','2026-12-01','active','now','now')")
            .bind(goal_id).execute(&pool).await.unwrap();
        pool.close().await;
    }
    let pool = target.pool().await;
    for sql in [
        "INSERT INTO bots (id, slug, display_name) VALUES ('22222222-2222-4222-8222-222222222222', 'scout', 'Scout here')",
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('c-target', 'Mine', 'desktop', '2026-12-01', '2026-12-01')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
    target.write("skills/custom/SKILL.md", "the target's own skill");
    target.write(
        "state-transfer/hand-over.json",
        r#"{"state":"moved","since":"2026-12-01T00:00:00Z","target":"vps","telegram":[],"routines":[],"triggers":[],"dreamingScheduled":false}"#,
    );
    let key = random_key();
    let bundle = export(&source, &key, ExportOptions::default()).await;

    let staged = stage_import(
        target.import(ImportMode::Merge),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    assert!(
        staged
            .notes
            .iter()
            .any(|note| note.contains("this server's own stay")),
        "{:?}",
        staged.notes
    );
    let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
    assert!(
        matches!(outcome, ApplyOutcome::Imported { .. }),
        "{outcome:?}"
    );
    let last = last_result(&target.home).unwrap();
    assert!(last.ok && last.kind == "merge", "{last:?}");
    assert!(
        last.notes.iter().any(|note| note.starts_with("Added ")),
        "{:?}",
        last.notes
    );

    // Its own files, data and settings stay; what it lacked came in.
    assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));
    assert_eq!(
        target.read("work/notes.md").as_deref(),
        Some("from the source")
    );
    assert_eq!(
        target.read("skills/custom/SKILL.md").as_deref(),
        Some("the target's own skill")
    );
    assert_eq!(
        target.read("space-files/s1/a.txt").as_deref(),
        Some("space file")
    );
    let pool = target.pool().await;
    assert_eq!(
        scalar(
            &pool,
            "SELECT display_name FROM bots WHERE id = '22222222-2222-4222-8222-222222222222'"
        )
        .await,
        "Scout here"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM conversations WHERE id IN ('c1', 'c-target')"
        )
        .await,
        2
    );
    assert_eq!(
        scalar(&pool, "SELECT id FROM operator_devices").await,
        "dev_target"
    );
    assert_eq!(
        scalar(&pool, "SELECT path FROM spaces").await,
        format!("{}/space-files/s1", target.real_home())
    );
    // The copy keeps the source running its Telegram and routines.
    assert_eq!(
        count(&pool, "SELECT enabled FROM bot_telegram_connections").await,
        0
    );
    assert_eq!(count(&pool, "SELECT enabled FROM agent_loops").await, 0);
    assert_eq!(
        count(&pool, "SELECT enabled FROM heartbeat_settings").await,
        1
    );
    assert_eq!(
        scalar(
            &pool,
            "SELECT status FROM heartbeat_goals WHERE id='source-watch'"
        )
        .await,
        "paused"
    );
    assert_eq!(
        scalar(
            &pool,
            "SELECT status FROM heartbeat_goals WHERE id='target-watch'"
        )
        .await,
        "active"
    );
    pool.close().await;
    let config = target.read("config.toml").unwrap();
    assert!(
        config.contains("host = \"0.0.0.0\"") && config.contains("thinking_level = \"high\""),
        "{config}"
    );
    let credentials =
        CredentialsConfig::load_from_path(&target.home.join("credentials.toml")).unwrap();
    assert_eq!(credentials.api_secret.as_deref(), Some("target-secret"));
    assert_eq!(credentials.tinyfish_api_key.as_deref(), Some("tf-key"));
    // The target keeps its own hand-over.
    assert_eq!(
        current_hand_over(&target.home).and_then(|h| h.target),
        Some("vps".to_owned())
    );

    // Undo takes the merge back out, and leaves what the target had.
    stage_undo(&target.home).unwrap();
    let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
    assert!(
        matches!(outcome, ApplyOutcome::Restored { .. }),
        "{outcome:?}"
    );
    assert_eq!(target.read("work/notes.md"), None);
    assert_eq!(target.read("space-files/s1/a.txt"), None);
    assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));
    assert_eq!(
        target.read("skills/custom/SKILL.md").as_deref(),
        Some("the target's own skill")
    );
    let pool = target.pool().await;
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM conversations WHERE id = 'c1'").await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM conversations WHERE id = 'c-target'"
        )
        .await,
        1
    );
    pool.close().await;
    assert!(!target
        .read("config.toml")
        .unwrap()
        .contains("thinking_level"));
    let credentials =
        CredentialsConfig::load_from_path(&target.home.join("credentials.toml")).unwrap();
    assert_eq!(credentials.tinyfish_api_key, None);
    assert_eq!(
        current_hand_over(&target.home).and_then(|h| h.target),
        Some("vps".to_owned())
    );

    // Undoing the undo brings the merge back.
    stage_undo(&target.home).unwrap();
    apply_pending(&target.home, &target.db()).await.unwrap();
    assert_eq!(
        target.read("work/notes.md").as_deref(),
        Some("from the source")
    );
    assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));
    let pool = target.pool().await;
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM conversations WHERE id IN ('c1', 'c-target')"
        )
        .await,
        2
    );
    pool.close().await;
}

#[tokio::test]
async fn an_import_replaces_the_state_keeps_the_servers_identity_and_undo_brings_it_back() {
    let source = source().await;
    let target = target().await;
    let key = random_key();
    let bundle = export(&source, &key, ExportOptions::default()).await;
    assert_eq!(inspect(&bundle).unwrap().server_name, "mac");
    // The target handed its own work to another server earlier.
    target.write(
        "state-transfer/hand-over.json",
        r#"{"state":"moved","since":"2026-12-01T00:00:00Z","target":"vps","telegram":[],"routines":[],"triggers":[],"dreamingScheduled":false}"#,
    );

    let staged = stage_import(
        target.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    assert!(staged.notes.iter().any(|note| note.contains("Telegram")));
    assert!(is_pending(&target.home));
    // Nothing the server runs on changed yet.
    assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));

    let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
    assert!(
        matches!(outcome, ApplyOutcome::Imported { .. }),
        "{outcome:?}"
    );
    assert!(!is_pending(&target.home));
    assert_eq!(
        target.read("work/notes.md").as_deref(),
        Some("from the source")
    );
    assert_eq!(target.read("work/old.txt"), None);
    assert_eq!(
        target.read("space-files/s1/a.txt").as_deref(),
        Some("space file")
    );
    assert!(target.home.join("skills/custom/SKILL.md").is_file());
    // Folders `init` makes are there even when the source had none of them.
    assert!(target.home.join("documents").is_dir());

    let pool = target.pool().await;
    assert_eq!(
        scalar(&pool, "SELECT id FROM operator_devices").await,
        "dev_target"
    );
    let moved = format!("{}/space-files/s1", target.real_home());
    assert_eq!(scalar(&pool, "SELECT path FROM spaces").await, moved);
    assert_eq!(
        scalar(&pool, "SELECT folder FROM mission_folders").await,
        moved
    );
    assert_eq!(
        count(&pool, "SELECT enabled FROM bot_telegram_connections").await,
        0
    );
    assert_eq!(count(&pool, "SELECT enabled FROM agent_loops").await, 0);
    assert_eq!(
        count(&pool, "SELECT enabled FROM heartbeat_settings").await,
        0
    );
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM trace_spans").await, 1);
    assert_imported_bot_data(&source, &pool, 1).await;
    assert_eq!(
        scalar(&pool, "SELECT title FROM conversations WHERE id = 'c1'").await,
        "Plan"
    );
    pool.close().await;

    let config = target.read("config.toml").unwrap();
    assert!(
        config.contains("port = 2222") && config.contains("thinking_level = \"high\""),
        "{config}"
    );
    assert!(
        config.contains("/opt/agent-browser") && !config.contains("9222"),
        "{config}"
    );
    let credentials =
        CredentialsConfig::load_from_path(&target.home.join("credentials.toml")).unwrap();
    assert_eq!(credentials.api_secret.as_deref(), Some("target-secret"));
    assert_eq!(credentials.tinyfish_api_key.as_deref(), Some("tf-key"));
    assert_eq!(credentials.profiles["keyed"].api_key.as_deref(), Some("k1"));
    assert!(!credentials.profiles.contains_key("signed-in"));
    let last = last_result(&target.home).unwrap();
    assert!(last.ok && last.kind == "import", "{last:?}");
    // That hand-over belonged to the replaced state: the new state runs its own work.
    assert_eq!(current_hand_over(&target.home), None);

    let from = stage_undo(&target.home).unwrap();
    assert!(is_pending(&target.home));
    let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
    assert!(
        matches!(&outcome, ApplyOutcome::Restored { from: restored, .. } if *restored == from),
        "{outcome:?}"
    );
    assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));
    assert_eq!(target.read("work/notes.md"), None);
    assert_eq!(
        current_hand_over(&target.home).and_then(|h| h.target),
        Some("vps".to_owned())
    );
    let pool = target.pool().await;
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM conversations WHERE id = 'c1'").await,
        0
    );
    assert_eq!(
        scalar(&pool, "SELECT id FROM operator_devices").await,
        "dev_target"
    );
    pool.close().await;
    let credentials =
        CredentialsConfig::load_from_path(&target.home.join("credentials.toml")).unwrap();
    assert_eq!(credentials.tinyfish_api_key, None);
    assert!(!target
        .read("config.toml")
        .unwrap()
        .contains("thinking_level"));
}

#[tokio::test]
async fn a_bundle_without_secrets_or_traces_leaves_them_out() {
    let source = source().await;
    let target = target().await;
    let key = random_key();
    let bundle = export(
        &source,
        &key,
        ExportOptions {
            secrets: false,
            traces: false,
            ..Default::default()
        },
    )
    .await;
    let manifest = inspect(&bundle).unwrap();
    assert!(!manifest.secrets && !manifest.traces);
    stage_import(
        target.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    apply_pending(&target.home, &target.db()).await.unwrap();
    let pool = target.pool().await;
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM trace_spans").await, 0);
    assert_imported_bot_data(&source, &pool, 0).await;
    pool.close().await;
    let credentials =
        CredentialsConfig::load_from_path(&target.home.join("credentials.toml")).unwrap();
    assert_eq!(credentials.api_secret.as_deref(), Some("target-secret"));
    assert_eq!(credentials.tinyfish_api_key, None);
}

#[tokio::test]
async fn a_failure_while_applying_puts_everything_back() {
    let source = source().await;
    let key = random_key();
    let bundle = export(&source, &key, ExportOptions::default()).await;
    for mode in [ImportMode::Replace, ImportMode::Merge] {
        let target = target().await;
        stage_import(target.import(mode), &bundle, BundleKey::Raw(key))
            .await
            .unwrap();
        // The settings break after staging: the database and folders already moved when the
        // apply reaches them.
        target.write("config.toml", "port = [");

        let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
        assert!(
            matches!(outcome, ApplyOutcome::Failed(_)),
            "{mode:?}: {outcome:?}"
        );
        assert!(!is_pending(&target.home));
        assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));
        assert_eq!(target.read("work/notes.md"), None, "{mode:?}");
        assert_eq!(target.read("config.toml").as_deref(), Some("port = ["));
        let pool = target.pool().await;
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM conversations WHERE id = 'c1'").await,
            0,
            "{mode:?}"
        );
        pool.close().await;
        assert!(!last_result(&target.home).unwrap().ok);
    }
}

#[tokio::test]
async fn an_apply_cut_short_is_put_back_at_the_next_start() {
    let target = target().await;
    let backup = target.home.join(DIR).join("backups/20261210000000-abcdef");
    std::fs::create_dir_all(backup.join("home")).unwrap();
    let work = target.home.join("work");
    let moved = backup.join("home/work");
    std::fs::rename(&work, &moved).unwrap();
    std::fs::write(
        backup.join("journal.json"),
        serde_json::json!({
            "state": "applying",
            "steps": [{ "op": "move", "from": work, "to": moved }],
        })
        .to_string(),
    )
    .unwrap();

    let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
    assert_eq!(outcome, ApplyOutcome::Nothing);
    assert_eq!(target.read("work/old.txt").as_deref(), Some("target's own"));
    assert!(!backup.exists());
    assert!(!last_result(&target.home).unwrap().ok);
}

#[tokio::test]
async fn a_wrong_key_or_newer_schema_is_refused_before_anything_is_staged() {
    let source = source().await;
    let target = target().await;
    let key = random_key();
    let bundle = export(&source, &key, ExportOptions::default()).await;
    let error = stage_import(
        target.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(random_key()),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("wrong"), "{error}");
    assert!(!is_pending(&target.home));

    let newer = target.home.join("newer.rdstate");
    let manifest = Manifest {
        schema_version: db::latest_schema_version() + 1,
        ..Manifest::default()
    };
    write_raw_bundle(&newer, manifest, &key, &[("meta.json", b"{}")]);
    let error = stage_import(
        target.import(ImportMode::Replace),
        &newer,
        BundleKey::Raw(key),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("newer RushDino"), "{error}");
    assert!(!is_pending(&target.home));
}

#[tokio::test]
async fn a_bundle_naming_a_path_outside_what_it_may_carry_is_refused() {
    let target = target().await;
    let key = random_key();
    for path in [
        "home/updates/staged.json",
        "credentials.toml",
        "home/work/../../x",
    ] {
        let evil = target.home.join("evil.rdstate");
        let manifest = Manifest {
            schema_version: db::latest_schema_version(),
            ..Manifest::default()
        };
        write_raw_bundle(&evil, manifest, &key, &[(path, b"x")]);
        let error = stage_import(
            target.import(ImportMode::Replace),
            &evil,
            BundleKey::Raw(key),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("never carries") || error.to_string().contains("unsafe"),
            "{path}: {error}"
        );
    }
    assert!(!is_pending(&target.home));
    let staging = target.home.join(DIR).join("staging");
    assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
}

/// Writes a bundle holding exactly `files`, bypassing the path check on write.
fn write_raw_bundle(path: &Path, manifest: Manifest, key: &[u8; 32], files: &[(&str, &[u8])]) {
    use std::io::Write as _;
    let (header, secret) = new_header(manifest, &BundleKey::Raw(*key));
    let mut sealing = SealingWriter::create(Vec::new(), &header, &secret).unwrap();
    let mut hash = <sha2::Sha256 as sha2::Digest>::new();
    for (name, content) in files {
        sealing.write_all(&[1]).unwrap();
        sealing
            .write_all(&(name.len() as u16).to_le_bytes())
            .unwrap();
        sealing.write_all(name.as_bytes()).unwrap();
        sealing.write_all(&0o600u32.to_le_bytes()).unwrap();
        sealing
            .write_all(&(content.len() as u64).to_le_bytes())
            .unwrap();
        sealing.write_all(content).unwrap();
        sha2::Digest::update(&mut hash, [1u8]);
        sha2::Digest::update(&mut hash, name.as_bytes());
        sha2::Digest::update(&mut hash, content);
    }
    let trailer = serde_json::json!({
        "entries": files.len(),
        "bytes": files.iter().map(|(_, content)| content.len()).sum::<usize>(),
        "sha256": hex::encode(sha2::Digest::finalize(hash)),
    })
    .to_string();
    sealing.write_all(&[0]).unwrap();
    sealing
        .write_all(&(trailer.len() as u32).to_le_bytes())
        .unwrap();
    sealing.write_all(trailer.as_bytes()).unwrap();
    std::fs::write(path, sealing.finish().unwrap()).unwrap();
}

#[tokio::test]
async fn a_hand_over_pauses_the_source_carries_its_work_on_and_resume_turns_it_back_on() {
    let source = source().await;
    let target = target().await;
    let key = random_key();
    let enabled = "SELECT (SELECT COUNT(*) FROM bot_telegram_connections WHERE enabled = 1) \
                   + (SELECT COUNT(*) FROM agent_loops WHERE enabled = 1)";
    let pool = source.pool().await;
    sqlx::query("UPDATE agent_loops SET enabled = 1")
        .execute(&pool)
        .await
        .unwrap();
    let paused = hand_over::pause(&source.home, &pool, true).await.unwrap();
    assert!(paused.heartbeat_enabled);
    assert_eq!(
        count(&pool, "SELECT enabled FROM heartbeat_settings").await,
        0
    );
    assert_eq!(
        (paused.telegram.clone(), paused.routines.clone()),
        (vec![SCOUT.to_owned()], vec!["r1".to_owned()])
    );
    assert_eq!(count(&pool, enabled).await, 0, "the source stops the work");
    // Pausing again is the same pause.
    assert_eq!(
        hand_over::pause(&source.home, &pool, false).await.unwrap(),
        paused
    );
    pool.close().await;

    let bundle = export(
        &source,
        &key,
        ExportOptions {
            hand_over: Some(paused),
            ..ExportOptions::default()
        },
    )
    .await;
    assert!(inspect(&bundle).unwrap().hand_over);
    let staged = stage_import(
        target.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    assert!(
        staged
            .notes
            .iter()
            .any(|note| note.contains("handed its work over")),
        "{:?}",
        staged.notes
    );
    apply_pending(&target.home, &target.db()).await.unwrap();
    let pool = target.pool().await;
    assert_eq!(count(&pool, enabled).await, 2, "the target runs the work");
    assert_eq!(
        count(&pool, "SELECT enabled FROM heartbeat_settings").await,
        1
    );
    pool.close().await;
    let credentials =
        CredentialsConfig::load_from_path(&target.home.join("credentials.toml")).unwrap();
    assert_eq!(
        credentials.profiles["signed-in"].refresh_token.as_deref(),
        Some("ref")
    );
    assert_eq!(credentials.api_secret.as_deref(), Some("target-secret"));
    let config = target.read("config.toml").unwrap();
    assert!(config.contains("scheduled = true"), "{config}");

    // The target took it: the source gives up the sign-ins and cannot pause again.
    let moved = hand_over::complete(&source.home, "railway".into()).unwrap();
    assert_eq!(
        (moved.state, moved.target.as_deref()),
        (HandOverState::Moved, Some("railway"))
    );
    let mut credentials =
        CredentialsConfig::load_from_path(&source.home.join("credentials.toml")).unwrap();
    assert!(hand_over::drop_sign_ins(&mut credentials));
    assert!(!credentials.profiles.contains_key("signed-in"));
    assert!(credentials.profiles.contains_key("keyed"));
    let pool = source.pool().await;
    assert!(hand_over::pause(&source.home, &pool, false).await.is_err());

    // "Resume here" turns the work back on.
    let resumed = hand_over::resume(&source.home, &pool)
        .await
        .unwrap()
        .unwrap();
    assert!(resumed.dreaming_scheduled);
    assert_eq!(
        count(&pool, "SELECT enabled FROM heartbeat_settings").await,
        1
    );
    assert_eq!(count(&pool, enabled).await, 2);
    assert!(hand_over::current(&source.home).is_none());
    assert!(hand_over::resume(&source.home, &pool)
        .await
        .unwrap()
        .is_none());
    pool.close().await;
}

fn git_in(repo: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[tokio::test]
async fn linked_spaces_are_copied_without_ignored_files_or_left_out() {
    // Space git runs pass `--no-lazy-fetch`, which git learned in 2.44.
    let modern_git = std::process::Command::new("git")
        .args(["--no-lazy-fetch", "version"])
        .output()
        .is_ok_and(|output| output.status.success());
    if !modern_git {
        eprintln!("skipped: this git is older than 2.44");
        return;
    }
    let source = source().await;
    let target = target().await;
    let key = random_key();
    let outside = tempfile::tempdir().unwrap();
    let outside_path = outside.path().canonicalize().unwrap();
    let plain = outside_path.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("a.txt"), "plain file").unwrap();
    let repo = outside_path.join("repo");
    std::fs::create_dir_all(repo.join("build")).unwrap();
    git_in(&repo, &["init", "-q"]);
    std::fs::write(repo.join(".gitignore"), "build/\n").unwrap();
    std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
    std::fs::write(repo.join("build/out.bin"), "ignored").unwrap();
    let gone = outside_path.join("gone");
    let pool = source.pool().await;
    for (id, name, path) in [
        ("l1", "Plain", &plain),
        ("l2", "Repo", &repo),
        ("l3", "Gone", &gone),
    ] {
        sqlx::query("INSERT INTO spaces (id, name, path, managed) VALUES (?1, ?2, ?3, 0)")
            .bind(id)
            .bind(name)
            .bind(path.to_string_lossy().into_owned())
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO mission_folders (mission_id, folder) VALUES ('m2', ?1)")
        .bind(plain.join("docs").to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();

    let listed = linked_spaces(&source.home, &pool).await.unwrap();
    let by_id = |id: &str| listed.iter().find(|space| space.id == id).unwrap();
    assert_eq!(listed.len(), 3, "the managed Space is not linked");
    assert_eq!(by_id("l1").suggested, LinkedMode::Copy);
    assert_eq!(by_id("l3").suggested, LinkedMode::Leave);
    let repo_space = by_id("l2");
    assert_eq!(
        (repo_space.suggested, repo_space.remote.as_deref()),
        (LinkedMode::Copy, None)
    );
    // .gitignore, main.rs and the repository's history; not build/out.bin.
    assert!(repo_space.files >= 3, "{repo_space:?}");

    // Cloning needs a remote.
    let refused = export_bundle(
        &source.home,
        &pool,
        &source.home.join("refused.rdstate"),
        BundleKey::Raw(key),
        ExportOptions {
            linked: [("l2".to_owned(), LinkedMode::Clone)].into(),
            ..ExportOptions::default()
        },
        "mac".into(),
    )
    .await;
    assert!(refused.is_err());
    pool.close().await;

    let bundle = export(&source, &key, ExportOptions::default()).await;
    let parent = tempfile::tempdir().unwrap();
    let parent_path = parent.path().canonicalize().unwrap();
    // Taken: the copy gets another name.
    std::fs::create_dir_all(parent_path.join("plain")).unwrap();
    let staged = import::stage_import_with(
        target.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key),
        Some(&parent_path),
    )
    .await
    .unwrap();
    let placed_plain = parent_path.join("plain 2");
    assert_eq!(
        std::fs::read_to_string(placed_plain.join("a.txt")).unwrap(),
        "plain file",
        "{:?}",
        staged.notes
    );
    let placed_repo = parent_path.join("repo");
    assert!(placed_repo.join("main.rs").is_file());
    assert!(placed_repo.join(".git/HEAD").is_file());
    assert!(!placed_repo.join("build/out.bin").exists());
    assert!(
        staged.notes.iter().any(|note| note.contains("\"Gone\"")),
        "{:?}",
        staged.notes
    );

    apply_pending(&target.home, &target.db()).await.unwrap();
    let pool = target.pool().await;
    assert_eq!(
        scalar(&pool, "SELECT path FROM spaces WHERE id = 'l1'").await,
        placed_plain.to_string_lossy()
    );
    assert_eq!(
        scalar(
            &pool,
            "SELECT folder FROM mission_folders WHERE mission_id = 'm2'"
        )
        .await,
        placed_plain.join("docs").to_string_lossy()
    );
    assert_eq!(
        scalar(&pool, "SELECT path FROM spaces WHERE id = 'l3'").await,
        gone.to_string_lossy()
    );
    pool.close().await;
}

#[tokio::test]
async fn context_backup_restores_exact_bytes_and_keeps_post_backup_withdrawals() {
    use crate::context_hub;
    let home = source().await;
    let pool = home.pool().await;
    let bytes = b"the original mix";
    let digest = rushdino_common::digest::sha256_hex(bytes);
    let file = context_hub::start(
        &pool,
        context_hub::StartRequest {
            conversation_id: "c1".into(),
            name: "mix.bin".into(),
            size: bytes.len() as u64,
            sha256: digest.clone(),
        },
    )
    .await
    .unwrap();
    context_hub::write_piece(&pool, &file.id, 0, bytes)
        .await
        .unwrap();
    context_hub::finish(&pool, &file.id).await.unwrap();
    sqlx::query("INSERT INTO context_handoff_source_grants(id,source_id,recipient_agent,target_conversation,granted_by) VALUES ('review',?,'22222222-2222-4222-8222-222222222222','desktop','operator')").bind(&file.id).execute(&pool).await.unwrap();
    let page = "---\ntype: note\n---\nReview the mix";
    let revision = rushdino_common::digest::sha256_hex(page);
    sqlx::query("INSERT INTO knowledge_revisions VALUES ('s1','notes.md',?,?)")
        .bind(&revision)
        .bind(page)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO knowledge_shares VALUES ('s1','notes.md',?)")
        .bind(&revision)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let key = random_key();
    let bundle = export(&home, &key, ExportOptions::default()).await;
    // A fresh runtime gets the pinned bytes.
    let dest = Server::new();
    stage_import(
        dest.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    apply_pending(&dest.home, &dest.db()).await.unwrap();
    let pool = dest.pool().await;
    assert_eq!(
        context_hub::read_piece(&pool, &file.id, 0).await.unwrap(),
        bytes
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM knowledge_shares").await,
        1
    );
    pool.close().await;
    // On the same server a later withdrawal must survive restoring the older bundle.
    stage_import(
        dest.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    let pool = dest.pool().await;
    sqlx::query(
        "UPDATE context_handoff_source_grants SET revoked_at=CURRENT_TIMESTAMP WHERE id='review'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM knowledge_shares")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    apply_pending(&dest.home, &dest.db()).await.unwrap();
    let pool = dest.pool().await;
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM context_handoff_source_grants WHERE revoked_at IS NULL"
        )
        .await,
        0
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM knowledge_shares").await,
        0
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM knowledge_revisions").await,
        1
    );
    pool.close().await;

    // Encrypting a backup does not make pre-existing damage in its database valid.
    let pool = home.pool().await;
    sqlx::query("DELETE FROM context_hub_pieces")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let corrupt = export(&home, &key, ExportOptions::default()).await;
    assert!(stage_import(
        dest.import(ImportMode::Replace),
        &corrupt,
        BundleKey::Raw(key)
    )
    .await
    .is_err());
    assert!(!is_pending(&dest.home));
}

async fn shared_paths(source: &Server, target: &Server) -> MergeHints {
    use base64::Engine as _;
    let salt = base64::engine::general_purpose::STANDARD.encode(random_key());
    let (left, right) = tokio::try_join!(
        inventory(source.home.clone(), salt.clone()),
        inventory(target.home.clone(), salt.clone())
    )
    .unwrap();
    let right: std::collections::HashSet<_> = right.into_iter().collect();
    MergeHints {
        salt,
        matches: left.into_iter().filter(|id| right.contains(id)).collect(),
    }
}

#[tokio::test]
async fn merge_hints_require_live_regular_files_and_cannot_replace() {
    let source = source().await;
    let target = target().await;
    let key = random_key();
    let path = "space-files/s1/already-here.bin";
    source.write(path, &"A".repeat(65536));
    target.write(path, &"B".repeat(65536));
    let hints = shared_paths(&source, &target).await;
    assert!(!hints.matches.is_empty());
    let bundle = export(
        &source,
        &key,
        ExportOptions {
            compress: true,
            merge_hints: Some(hints),
            ..Default::default()
        },
    )
    .await;
    assert!(inspect(&bundle).unwrap().file_bytes < 65536);
    assert!(stage_import(
        target.import(ImportMode::Replace),
        &bundle,
        BundleKey::Raw(key)
    )
    .await
    .is_err());
    stage_import(
        target.import(ImportMode::Merge),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    std::fs::remove_file(target.home.join(path)).unwrap();
    assert!(matches!(
        apply_pending(&target.home, &target.database).await.unwrap(),
        ApplyOutcome::Failed(_)
    ));
    assert_eq!(
        count(
            &target.pool().await,
            "SELECT COUNT(*) FROM bots WHERE id='22222222-2222-4222-8222-222222222222'"
        )
        .await,
        0
    );
    assert!(stage_import(
        target.import(ImportMode::Merge),
        &bundle,
        BundleKey::Raw(key)
    )
    .await
    .is_err());
    target.write(path, "updated");
    stage_import(
        target.import(ImportMode::Merge),
        &bundle,
        BundleKey::Raw(key),
    )
    .await
    .unwrap();
    assert!(matches!(
        apply_pending(&target.home, &target.database).await.unwrap(),
        ApplyOutcome::Imported { .. }
    ));
    assert_eq!(target.read(path).as_deref(), Some("updated"));
    assert_eq!(
        target.read("space-files/s1/a.txt").as_deref(),
        Some("space file")
    );
    stage_undo(&target.home).unwrap();
    apply_pending(&target.home, &target.database).await.unwrap();
    assert_eq!(target.read(path).as_deref(), Some("updated"));
    assert!(target.read("space-files/s1/a.txt").is_none());
}

/// A catalog travels, while its device token belongs to the server that created it.
async fn local_catalog(pool: &SqlitePool, space: &str, device: &str, item: &str, token: &str) {
    sqlx::query("INSERT INTO space_local_catalogs (space_id,device_name,last_seen) VALUES (?,?, '2026-12-01T00:00:00Z')")
        .bind(space).bind(device).execute(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO space_local_entries (space_id,local_id,path,kind) VALUES (?, ?, ?, 'doc')",
    )
    .bind(space)
    .bind(item)
    .bind(format!("@local/{item}.md"))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO space_local_grants (space_id,token_hash) VALUES (?,?)")
        .bind(space)
        .bind(token)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn local_catalog_transfer_preserves_destination_on_merge_and_revokes_on_replace() {
    let source = source().await;
    let pool = source.pool().await;
    local_catalog(&pool, "s1", "Source Mac", "source-item", "source-hash").await;
    let second_path = source.home.join("space-files/s2");
    std::fs::create_dir_all(&second_path).unwrap();
    sqlx::query("INSERT INTO spaces (id,name,path,managed) VALUES ('s2','Second',?,1)")
        .bind(second_path.to_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    local_catalog(&pool, "s2", "Source laptop", "second-item", "second-hash").await;
    pool.close().await;
    let key = random_key();
    let bundle = export(&source, &key, ExportOptions::default()).await;

    for mode in [ImportMode::Merge, ImportMode::Replace] {
        let target = target().await;
        let pool = target.pool().await;
        let target_path = target.home.join("space-files/s1");
        std::fs::create_dir_all(&target_path).unwrap();
        sqlx::query("INSERT INTO spaces (id,name,path,managed) VALUES ('s1','Target',?,1)")
            .bind(target_path.to_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
        local_catalog(&pool, "s1", "Target Mac", "target-item", "target-hash").await;
        pool.close().await;
        stage_import(target.import(mode), &bundle, BundleKey::Raw(key))
            .await
            .unwrap();
        let outcome = apply_pending(&target.home, &target.db()).await.unwrap();
        assert!(
            matches!(outcome, ApplyOutcome::Imported { .. }),
            "{outcome:?}"
        );
        let pool = target.pool().await;
        assert_eq!(
            scalar(
                &pool,
                "SELECT device_name FROM space_local_catalogs WHERE space_id='s2'"
            )
            .await,
            "Source laptop"
        );
        assert_eq!(count(&pool, "SELECT COUNT(*) FROM space_local_entries WHERE space_id='s2' AND local_id='second-item' AND active=1").await, 1);
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM space_local_grants WHERE space_id='s2'"
            )
            .await,
            0
        );
        match mode {
            ImportMode::Merge => {
                assert_eq!(
                    scalar(
                        &pool,
                        "SELECT device_name FROM space_local_catalogs WHERE space_id='s1'"
                    )
                    .await,
                    "Target Mac"
                );
                assert_eq!(
                    scalar(
                        &pool,
                        "SELECT local_id FROM space_local_entries WHERE space_id='s1'"
                    )
                    .await,
                    "target-item"
                );
                assert_eq!(
                    scalar(
                        &pool,
                        "SELECT token_hash FROM space_local_grants WHERE space_id='s1'"
                    )
                    .await,
                    "target-hash"
                );
            }
            ImportMode::Replace => {
                assert_eq!(
                    scalar(
                        &pool,
                        "SELECT device_name FROM space_local_catalogs WHERE space_id='s1'"
                    )
                    .await,
                    "Source Mac"
                );
                assert_eq!(
                    scalar(
                        &pool,
                        "SELECT local_id FROM space_local_entries WHERE space_id='s1'"
                    )
                    .await,
                    "source-item"
                );
                assert_eq!(
                    count(
                        &pool,
                        "SELECT COUNT(*) FROM space_local_grants WHERE space_id='s1'"
                    )
                    .await,
                    0
                );
            }
        }
        pool.close().await;
    }
}

#[tokio::test]
async fn staged_legacy_bot_files_and_tokens_follow_the_database_identity() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path();
    let database = source.join("database/data.db");
    std::fs::create_dir_all(database.parent().unwrap()).unwrap();
    std::fs::create_dir_all(source.join("home/agents/writer")).unwrap();
    std::fs::create_dir_all(source.join("config")).unwrap();
    std::fs::write(source.join("home/agents/writer/note"), "private").unwrap();
    std::fs::write(
        source.join("config/credentials.toml"),
        "[telegram_bot_tokens]\nwriter = 'token'\n",
    )
    .unwrap();
    let pool = db::open_and_migrate(&database).await.unwrap();
    sqlx::query("DELETE FROM bot_file_rekeys")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_file_rekeys(old_id,new_id) VALUES('writer',?)")
        .bind(SCOUT)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    import::migrate_staged_bot_files(source, &database)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(source.join(format!("home/agents/{SCOUT}/note"))).unwrap(),
        "private"
    );
    assert!(!source.join("home/agents/writer").exists());
    let credentials =
        CredentialsConfig::load_from_path(&source.join("config/credentials.toml")).unwrap();
    assert_eq!(
        credentials
            .telegram_bot_tokens
            .get(SCOUT)
            .map(String::as_str),
        Some("token")
    );
    assert!(!credentials.telegram_bot_tokens.contains_key("writer"));
}
